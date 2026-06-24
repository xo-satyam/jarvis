//! Cross-platform abstraction layer (Plan §1.4).
//!
//! Every OS-specific capability is a trait; core logic calls the trait, never
//! the platform directly. Concrete impls live in `mac.rs` / `win.rs` /
//! `linux.rs` and are selected at compile time. Where a capability is best
//! served by a shell-out (e.g. `say`, `open`) we keep it here to stay buildable
//! across toolchains; richer native APIs slot in behind the same trait.

use crate::error::Result;

pub mod paths;
pub use paths::{config_dir, data_dir, models_dir};

/// System text-to-speech (zero-latency fallback to Piper).
pub trait SystemTts: Send + Sync {
    fn speak(&self, text: &str, speed: f32) -> Result<()>;
    fn stop(&self);
}

/// Launch / focus / control applications.
pub trait AppControl: Send + Sync {
    fn launch(&self, app: &str) -> Result<()>;
    fn open_url(&self, url: &str) -> Result<()>;
}

/// Auto-start at login.
pub trait AutoStart: Send + Sync {
    fn enable(&self) -> Result<()>;
    fn disable(&self) -> Result<()>;
    fn is_enabled(&self) -> bool;
}

/// Clipboard access (preferred text-entry path over synthetic keystrokes —
/// see plan's enigo notes on non-US keyboard layouts).
pub trait Clipboard: Send + Sync {
    fn set_text(&self, text: &str) -> Result<()>;
    fn get_text(&self) -> Result<String>;
}

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::Platform;

#[cfg(target_os = "windows")]
mod win;
#[cfg(target_os = "windows")]
pub use win::Platform;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::Platform;

/// Construct the platform implementation for the current OS.
pub fn current() -> Platform {
    Platform::new()
}

/// Convenience: open a URL in the default browser via the current platform.
pub fn current_open_url(url: &str) -> crate::error::Result<()> {
    current().open_url(url)
}

/// OS short name for telemetry / dashboards.
pub fn os_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}
