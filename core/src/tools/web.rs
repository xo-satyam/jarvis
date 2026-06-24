//! Web tools (Plan §4.1 WEB capability).
//!
//! HTTP via a single shared reqwest client (observability::http_client) — the
//! plan's "one Client, always" rule to avoid port exhaustion. Web content is
//! UNTRUSTED: callers must route results through the trust boundary
//! (read-only, no chaining). Uses DuckDuckGo's instant-answer API (no key).

use super::{Tool, ToolArgs, ToolOutput};
use crate::error::{JarvisError, Result};
use crate::safety::ToolRisk;

pub struct WebSearchTool;

impl Tool for WebSearchTool {
    fn command(&self) -> &'static str {
        "web.search"
    }
    fn risk(&self) -> ToolRisk {
        // Read-only; low risk, but output is untrusted content.
        ToolRisk { base: 0.2, destructive: false }
    }
    fn execute(&self, a: &ToolArgs) -> Result<ToolOutput> {
        let query = a
            .text
            .as_deref()
            .ok_or_else(|| JarvisError::InvalidInput("search for what, sir?".into()))?;
        let client = crate::observability::http_client();
        let url = "https://api.duckduckgo.com/";
        let resp = client
            .get(url)
            .header("User-Agent", "JARVIS/0.1.0")
            .query(&[("q", query), ("format", "json"), ("no_html", "1")])
            .send()
            .map_err(|e| JarvisError::NetworkTimeout(e.to_string()))?;
        let json: serde_json::Value = resp
            .json()
            .map_err(|e| JarvisError::Other(format!("bad search response: {e}")))?;
        let abstract_text = json
            .get("AbstractText")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        let answer = json.get("Answer").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
        let summary = answer
            .or(abstract_text)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("I searched for '{query}' but found no instant answer, sir."));
        Ok(ToolOutput::ok(summary))
    }
}
