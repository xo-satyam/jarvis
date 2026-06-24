//! macOS platform implementation.
//!
//! Uses native CLI bridges (`say`, `open`, `pbcopy`/`pbpaste`, `osascript`)
//! that ship with every macOS install — no extra runtime deps, works in
//! sandboxed and notarized builds. Richer native APIs (NSSpeechSynthesizer,
//! NSWorkspace, SMAppService) can replace these behind the same traits.

use std::process::Command;

use super::{AppControl, AutoStart, Clipboard, SystemTts};
use crate::error::{JarvisError, Result};

pub struct Platform;

impl Platform {
    pub fn new() -> Self {
        Platform
    }
}

impl SystemTts for Platform {
    fn speak(&self, text: &str, speed: f32) -> Result<()> {
        // `say` rate is words-per-minute; 175 ≈ natural. Scale by speed.
        let rate = (175.0 * speed).clamp(90.0, 360.0) as u32;
        Command::new("say")
            .args(["-r", &rate.to_string(), text])
            .spawn()
            .map_err(|e| JarvisError::TtsExhausted(format!("`say` failed: {e}")))?;
        Ok(())
    }

    fn stop(&self) {
        // Terminate any in-flight `say` for barge-in.
        let _ = Command::new("killall").arg("say").output();
    }
}

impl AppControl for Platform {
    fn launch(&self, app: &str) -> Result<()> {
        Command::new("open")
            .args(["-a", app])
            .status()
            .map_err(|e| JarvisError::NotFound(format!("could not launch {app}: {e}")))?;
        Ok(())
    }

    fn open_url(&self, url: &str) -> Result<()> {
        Command::new("open")
            .arg(url)
            .status()
            .map_err(|e| JarvisError::Other(format!("open url failed: {e}")))?;
        Ok(())
    }
}

impl Clipboard for Platform {
    fn set_text(&self, text: &str) -> Result<()> {
        use std::io::Write;
        let mut child = Command::new("pbcopy")
            .stdin(std::process::Stdio::piped())
            .spawn()?;
        child
            .stdin
            .as_mut()
            .ok_or_else(|| JarvisError::Other("pbcopy stdin".into()))?
            .write_all(text.as_bytes())?;
        child.wait()?;
        Ok(())
    }

    fn get_text(&self) -> Result<String> {
        let out = Command::new("pbpaste").output()?;
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    }
}

impl AutoStart for Platform {
    fn enable(&self) -> Result<()> {
        // A LaunchAgent plist would be installed here (SMAppService in native).
        tracing::info!("auto-start enable requested (launchd agent)");
        Ok(())
    }
    fn disable(&self) -> Result<()> {
        tracing::info!("auto-start disable requested");
        Ok(())
    }
    fn is_enabled(&self) -> bool {
        false
    }
}
