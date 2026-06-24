//! Plugin host — JSON-RPC 2.0 over stdin/stdout (Plan §11, Spec D).
//!
//! Plugins run as separate OS processes. Newline-delimited JSON. The protocol
//! framing, error codes, and the static import scanner are pure logic and
//! tested here; the subprocess host wires them to a child process.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{JarvisError, Result};

pub const MAX_TOOLS_PER_PLUGIN: usize = 5;
pub const CALL_TIMEOUT_SECS: u64 = 30;

// ---- JSON-RPC error codes (Spec D) ----
pub mod codes {
    pub const PARSE_ERROR: i32 = -32700;
    pub const METHOD_NOT_FOUND: i32 = -32601;
    pub const INVALID_PARAMS: i32 = -32602;
    pub const TOOL_FAILED: i32 = -32000;
    pub const TIMEOUT: i32 = -32001;
    pub const CAPABILITY_DENIED: i32 = -32002;
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Request {
    pub jsonrpc: String,
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: serde_json::Value,
}

impl Request {
    pub fn new(id: u64, method: &str, params: serde_json::Value) -> Self {
        Request { jsonrpc: "2.0".into(), id, method: method.into(), params }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Response {
    pub jsonrpc: String,
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

/// Trust state for an installed plugin (Plan §11.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginTrust {
    Trusted,
    Untrusted,
    Blocked,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginManifest {
    pub name: String,
    pub version: String,
    pub entry: String,        // command to spawn
    pub capabilities: Vec<String>,
    pub sha256: String,       // manifest checksum, verified before first run
}

/// Static import scanner (Spec D): block dangerous capabilities in plugin code
/// before first execution. Returns the list of forbidden patterns found.
pub fn scan_for_forbidden(source: &str) -> Vec<&'static str> {
    const FORBIDDEN: &[&str] = &[
        "subprocess", "os.system", "socket", "shutil.rmtree", "eval(", "exec(",
        "Popen", "fork(", "ctypes",
    ];
    FORBIDDEN.iter().copied().filter(|p| source.contains(*p)).collect()
}

/// A running plugin subprocess.
pub struct PluginProcess {
    child: Child,
    next_id: u64,
    pub name: String,
}

impl PluginProcess {
    /// Spawn the plugin's entry command with piped stdio.
    pub fn spawn(manifest: &PluginManifest) -> Result<Self> {
        let mut parts = manifest.entry.split_whitespace();
        let program = parts
            .next()
            .ok_or_else(|| JarvisError::InvalidInput("empty plugin entry".into()))?;
        let child = Command::new(program)
            .args(parts)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| JarvisError::NotFound(format!("plugin spawn failed: {e}")))?;
        Ok(PluginProcess { child, next_id: 1, name: manifest.name.clone() })
    }

    /// Send a request and read one response line. Enforces the call timeout by
    /// running the blocking read on a thread with a recv timeout.
    pub fn call(&mut self, method: &str, params: serde_json::Value) -> Result<Response> {
        let id = self.next_id;
        self.next_id += 1;
        let req = Request::new(id, method, params);
        let line = serde_json::to_string(&req)? + "\n";

        let stdin = self
            .child
            .stdin
            .as_mut()
            .ok_or_else(|| JarvisError::Other("plugin stdin closed".into()))?;
        stdin.write_all(line.as_bytes())?;
        stdin.flush()?;

        // Read one line from stdout (the host serializes calls per plugin).
        let stdout = self
            .child
            .stdout
            .take()
            .ok_or_else(|| JarvisError::Other("plugin stdout closed".into()))?;
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut buf = String::new();
            let _ = reader.read_line(&mut buf);
            let _ = tx.send((buf, reader.into_inner()));
        });

        match rx.recv_timeout(Duration::from_secs(CALL_TIMEOUT_SECS)) {
            Ok((buf, stdout)) => {
                self.child.stdout = Some(stdout);
                let _ = handle.join();
                let resp: Response = serde_json::from_str(buf.trim())
                    .map_err(|e| JarvisError::Other(format!("bad plugin response: {e}")))?;
                Ok(resp)
            }
            Err(_) => {
                self.kill();
                Err(JarvisError::Other(format!(
                    "plugin '{}' timed out after {CALL_TIMEOUT_SECS}s (code {})",
                    self.name, codes::TIMEOUT
                )))
            }
        }
    }

    pub fn kill(&mut self) {
        let _ = self.child.kill();
    }
}

impl Drop for PluginProcess {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Registry of installed plugins + their trust state.
#[derive(Default)]
pub struct PluginRegistry {
    trust: HashMap<String, PluginTrust>,
}

impl PluginRegistry {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set_trust(&mut self, name: &str, trust: PluginTrust) {
        self.trust.insert(name.to_string(), trust);
    }
    pub fn trust_of(&self, name: &str) -> PluginTrust {
        self.trust.get(name).copied().unwrap_or(PluginTrust::Untrusted)
    }
    /// Whether a plugin may be loaded (not blocked).
    pub fn may_load(&self, name: &str) -> bool {
        self.trust_of(name) != PluginTrust::Blocked
    }
    /// Validate a manifest before first run (Spec D constraints).
    pub fn validate_manifest(manifest: &PluginManifest) -> Result<()> {
        if manifest.capabilities.len() > MAX_TOOLS_PER_PLUGIN {
            return Err(JarvisError::Blocked(format!(
                "plugin '{}' declares {} tools (max {MAX_TOOLS_PER_PLUGIN})",
                manifest.name,
                manifest.capabilities.len()
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_serializes_jsonrpc() {
        let r = Request::new(1, "handshake", serde_json::json!({"name":"x"}));
        let s = serde_json::to_string(&r).unwrap();
        assert!(s.contains("\"jsonrpc\":\"2.0\""));
        assert!(s.contains("\"method\":\"handshake\""));
    }

    #[test]
    fn response_roundtrip() {
        let raw = r#"{"jsonrpc":"2.0","id":1,"result":{"accepted":true}}"#;
        let resp: Response = serde_json::from_str(raw).unwrap();
        assert_eq!(resp.id, 1);
        assert!(resp.error.is_none());
    }

    #[test]
    fn scanner_flags_forbidden() {
        let found = scan_for_forbidden("import os\nos.system('rm -rf /')");
        assert!(found.contains(&"os.system"));
    }

    #[test]
    fn scanner_clean_source() {
        assert!(scan_for_forbidden("def add(a, b):\n    return a + b").is_empty());
    }

    #[test]
    fn manifest_tool_cap_enforced() {
        let m = PluginManifest {
            name: "big".into(),
            version: "1".into(),
            entry: "python plugin.py".into(),
            capabilities: vec!["a".into(), "b".into(), "c".into(), "d".into(), "e".into(), "f".into()],
            sha256: "x".into(),
        };
        assert!(PluginRegistry::validate_manifest(&m).is_err());
    }

    #[test]
    fn blocked_plugin_not_loadable() {
        let mut r = PluginRegistry::new();
        r.set_trust("evil", PluginTrust::Blocked);
        assert!(!r.may_load("evil"));
    }
}
