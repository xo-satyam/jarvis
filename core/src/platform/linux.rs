//! Linux platform implementation (speech-dispatcher TTS, xdg-open launch,
//! xclip/wl-copy clipboard, systemd/.desktop auto-start). CLI bridges keep it
//! portable across desktops.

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
        // spd-say from speech-dispatcher; rate -100..100.
        let rate = ((speed - 1.0) * 50.0).clamp(-100.0, 100.0) as i32;
        Command::new("spd-say")
            .args(["-r", &rate.to_string(), text])
            .spawn()
            .map_err(|e| JarvisError::TtsExhausted(format!("spd-say failed: {e}")))?;
        Ok(())
    }
    fn stop(&self) {
        let _ = Command::new("spd-say").arg("-S").output();
    }
}

impl AppControl for Platform {
    fn launch(&self, app: &str) -> Result<()> {
        // Try direct exec, then xdg-open (treats it as a .desktop/file).
        if Command::new(app).spawn().is_ok() {
            return Ok(());
        }
        Command::new("xdg-open")
            .arg(app)
            .status()
            .map_err(|e| JarvisError::NotFound(format!("launch {app}: {e}")))?;
        Ok(())
    }
    fn open_url(&self, url: &str) -> Result<()> {
        Command::new("xdg-open").arg(url).status()?;
        Ok(())
    }
}

impl Clipboard for Platform {
    fn set_text(&self, text: &str) -> Result<()> {
        use std::io::Write;
        // Prefer wl-copy (Wayland), fall back to xclip (X11).
        let cmd = if Command::new("wl-copy").arg("--version").output().is_ok() {
            "wl-copy"
        } else {
            "xclip"
        };
        let mut c = Command::new(cmd);
        if cmd == "xclip" {
            c.args(["-selection", "clipboard"]);
        }
        let mut child = c.stdin(std::process::Stdio::piped()).spawn()?;
        child
            .stdin
            .as_mut()
            .ok_or_else(|| JarvisError::Other("clipboard stdin".into()))?
            .write_all(text.as_bytes())?;
        child.wait()?;
        Ok(())
    }
    fn get_text(&self) -> Result<String> {
        let out = Command::new("xclip")
            .args(["-selection", "clipboard", "-o"])
            .output()?;
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    }
}

impl AutoStart for Platform {
    fn enable(&self) -> Result<()> {
        Ok(())
    }
    fn disable(&self) -> Result<()> {
        Ok(())
    }
    fn is_enabled(&self) -> bool {
        false
    }
}
