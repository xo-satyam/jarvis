//! Per-OS storage paths (Plan §15.2, Deployment table).
//!
//! macOS:   ~/Library/Jarvis
//! Windows: %APPDATA%/Jarvis
//! Linux:   ~/.local/share/jarvis (data), ~/.config/jarvis (config)

use std::path::PathBuf;

/// Config directory (where `config.json` lives).
pub fn config_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        dirs::home_dir()
            .unwrap_or_default()
            .join("Library")
            .join("Jarvis")
    }
    #[cfg(target_os = "windows")]
    {
        dirs::config_dir().unwrap_or_default().join("Jarvis")
    }
    #[cfg(target_os = "linux")]
    {
        dirs::config_dir().unwrap_or_default().join("jarvis")
    }
}

/// Data directory (databases, logs).
pub fn data_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        config_dir()
    }
    #[cfg(target_os = "windows")]
    {
        config_dir()
    }
    #[cfg(target_os = "linux")]
    {
        dirs::data_dir().unwrap_or_default().join("jarvis")
    }
}

/// Where downloaded GGUF / voice models are stored.
pub fn models_dir() -> PathBuf {
    data_dir().join("models")
}
