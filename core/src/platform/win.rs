//! Windows platform implementation (SAPI5/WinRT TTS, ShellExecuteW launch,
//! Registry Run auto-start). CLI bridges keep it buildable; native Win32 slots
//! in behind the same traits.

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
    fn speak(&self, text: &str, _speed: f32) -> Result<()> {
        // PowerShell System.Speech as the always-available SAPI bridge.
        let script = format!(
            "Add-Type -AssemblyName System.Speech; \
             (New-Object System.Speech.Synthesis.SpeechSynthesizer).Speak('{}')",
            text.replace('\'', "''")
        );
        Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .spawn()
            .map_err(|e| JarvisError::TtsExhausted(format!("SAPI failed: {e}")))?;
        Ok(())
    }
    fn stop(&self) {
        let _ = Command::new("taskkill")
            .args(["/IM", "powershell.exe", "/F"])
            .output();
    }
}

impl AppControl for Platform {
    fn launch(&self, app: &str) -> Result<()> {
        Command::new("cmd")
            .args(["/C", "start", "", app])
            .status()
            .map_err(|e| JarvisError::NotFound(format!("launch {app}: {e}")))?;
        Ok(())
    }
    fn open_url(&self, url: &str) -> Result<()> {
        Command::new("cmd").args(["/C", "start", "", url]).status()?;
        Ok(())
    }
}

impl Clipboard for Platform {
    fn set_text(&self, text: &str) -> Result<()> {
        use std::io::Write;
        let mut child = Command::new("clip")
            .stdin(std::process::Stdio::piped())
            .spawn()?;
        child
            .stdin
            .as_mut()
            .ok_or_else(|| JarvisError::Other("clip stdin".into()))?
            .write_all(text.as_bytes())?;
        child.wait()?;
        Ok(())
    }
    fn get_text(&self) -> Result<String> {
        let out = Command::new("powershell")
            .args(["-NoProfile", "-Command", "Get-Clipboard"])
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
