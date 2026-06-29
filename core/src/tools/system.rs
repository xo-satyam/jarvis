//! System & app tools (Plan §4.1 SYSTEM / APPS capabilities).

use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{Tool, ToolArgs, ToolOutput};
use crate::error::{JarvisError, Result};
use crate::platform::{self, AppControl};
use crate::safety::ToolRisk;

fn low_risk() -> ToolRisk {
    ToolRisk { base: 0.0, destructive: false }
}

/// Current local time (reflex `system.time`). Risk 0.0 (AUTO).
pub struct TimeTool;
impl Tool for TimeTool {
    fn command(&self) -> &'static str {
        "system.time"
    }
    fn risk(&self) -> ToolRisk {
        low_risk()
    }
    fn execute(&self, _a: &ToolArgs) -> Result<ToolOutput> {
        // Local time via the OS `date` (honours the user's timezone). Falls
        // back to a UTC computation only if `date` is unavailable.
        let local = Command::new("date")
            .arg("+%-I:%M %p %Z")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let msg = match local {
            Some(t) => format!("It's {t}, sir."),
            None => {
                let secs = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                format!("It's {:02}:{:02} UTC, sir.", (secs / 3600) % 24, (secs / 60) % 60)
            }
        };
        Ok(ToolOutput::ok(msg))
    }
}

pub struct DateTool;
impl Tool for DateTool {
    fn command(&self) -> &'static str {
        "system.date"
    }
    fn risk(&self) -> ToolRisk {
        low_risk()
    }
    fn execute(&self, _a: &ToolArgs) -> Result<ToolOutput> {
        // Shell out to `date` for a locale-correct string without extra crates.
        let out = Command::new("date").arg("+%A, %e %B %Y").output();
        let s = out
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|| "today".into());
        Ok(ToolOutput::ok(format!("Today is {s}, sir.")))
    }
}

pub struct BatteryTool;
impl Tool for BatteryTool {
    fn command(&self) -> &'static str {
        "system.battery"
    }
    fn risk(&self) -> ToolRisk {
        low_risk()
    }
    fn execute(&self, _a: &ToolArgs) -> Result<ToolOutput> {
        let snap = crate::monitor::battery_snapshot();
        Ok(ToolOutput::ok(match snap {
            Some(b) => format!(
                "Battery is at {}%{}.",
                b.percent,
                if b.on_ac { ", on AC power" } else { "" }
            ),
            None => "I couldn't read the battery, sir — this device may not have one.".into(),
        }))
    }
}

pub struct SysInfoTool;
impl Tool for SysInfoTool {
    fn command(&self) -> &'static str {
        "system.info"
    }
    fn risk(&self) -> ToolRisk {
        low_risk()
    }
    fn execute(&self, _a: &ToolArgs) -> Result<ToolOutput> {
        let info = crate::monitor::system_snapshot();
        Ok(ToolOutput::ok(format!(
            "CPU at {:.0}%, {:.1} GB of {:.1} GB RAM in use, sir.",
            info.cpu_percent,
            info.used_ram_gb,
            info.total_ram_gb
        )))
    }
}

/// Volume controls use OS keys via the platform layer where possible. On macOS
/// we drive via `osascript`; verification reads the value back.
pub struct VolumeUpTool;
impl Tool for VolumeUpTool {
    fn command(&self) -> &'static str {
        "system.volume_up"
    }
    fn risk(&self) -> ToolRisk {
        low_risk()
    }
    fn execute(&self, _a: &ToolArgs) -> Result<ToolOutput> {
        set_relative_volume(10)
    }
}

pub struct VolumeDownTool;
impl Tool for VolumeDownTool {
    fn command(&self) -> &'static str {
        "system.volume_down"
    }
    fn risk(&self) -> ToolRisk {
        low_risk()
    }
    fn execute(&self, _a: &ToolArgs) -> Result<ToolOutput> {
        set_relative_volume(-10)
    }
}

pub struct MuteTool;
impl Tool for MuteTool {
    fn command(&self) -> &'static str {
        "system.mute"
    }
    fn risk(&self) -> ToolRisk {
        low_risk()
    }
    fn execute(&self, _a: &ToolArgs) -> Result<ToolOutput> {
        #[cfg(target_os = "macos")]
        {
            let _ = Command::new("osascript")
                .args(["-e", "set volume output muted true"])
                .status();
            return Ok(ToolOutput::ok("Muted, sir."));
        }
        #[allow(unreachable_code)]
        Ok(ToolOutput::unverified("Mute requested."))
    }
}

fn set_relative_volume(delta: i32) -> Result<ToolOutput> {
    #[cfg(target_os = "macos")]
    {
        // Read current, clamp, set, then read back to verify (post-condition).
        let read = || -> Option<i32> {
            let o = Command::new("osascript")
                .args(["-e", "output volume of (get volume settings)"])
                .output()
                .ok()?;
            String::from_utf8(o.stdout).ok()?.trim().parse().ok()
        };
        let cur = read().unwrap_or(50);
        let next = (cur + delta).clamp(0, 100);
        let _ = Command::new("osascript")
            .args(["-e", &format!("set volume output volume {next}")])
            .status();
        let after = read().unwrap_or(cur);
        return Ok(if after == next {
            ToolOutput::ok(format!("Volume {}.", if delta > 0 { "up" } else { "down" }))
        } else {
            ToolOutput::unverified("Volume change requested but not verified.")
        });
    }
    #[allow(unreachable_code)]
    {
        let _ = delta;
        Ok(ToolOutput::unverified("Volume change requested."))
    }
}

/// Launch an application by name (reflex `app.launch`). Risk 0.0 (AUTO).
pub struct AppLaunchTool;
impl Tool for AppLaunchTool {
    fn command(&self) -> &'static str {
        "app.launch"
    }
    fn risk(&self) -> ToolRisk {
        ToolRisk { base: 0.1, destructive: false }
    }
    fn execute(&self, a: &ToolArgs) -> Result<ToolOutput> {
        let app = a
            .text
            .as_deref()
            .ok_or_else(|| JarvisError::InvalidInput("which app, sir?".into()))?;
        platform::current().launch(app)?;
        Ok(ToolOutput::ok(format!("Opening {app}, sir.")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_tool_message() {
        let out = TimeTool.execute(&ToolArgs::none()).unwrap();
        assert!(out.message.contains(':')); // a clock time, local or UTC
        assert!(out.verified);
    }

    #[test]
    fn app_launch_requires_arg() {
        assert!(AppLaunchTool.execute(&ToolArgs::none()).is_err());
    }
}
