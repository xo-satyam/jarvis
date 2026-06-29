//! Settings schema + validation (Spec E).
//!
//! Single JSON file at a per-OS config dir. Versioned. On load every field is
//! type-checked, ranges enforced, unknown keys warned, missing keys filled from
//! defaults, invalid values reset to default. An invalid `config_version`
//! triggers migration or reset.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::error::Result;

pub const CONFIG_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub config_version: u32,
    pub activation: Activation,
    pub voice: Voice,
    pub models: Models,
    pub privacy: Privacy,
    pub vision: Vision,
    pub appearance: Appearance,
    pub plugins: Plugins,
    pub advanced: Advanced,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Activation {
    pub hotkey: String,
    pub wake_word_enabled: bool,
    pub wake_word: String,
    pub sleep_timer_seconds: u32,
    pub push_to_talk_mode: bool,
    /// Triple-modifier press window (Spec: 600ms).
    pub triple_press_window_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Voice {
    pub stt_provider: String,
    pub stt_model: String,
    pub tts_provider: String,
    pub tts_voice: String,
    pub tts_speed: f32,
    pub system_tts_fallback: bool,
    /// Trailing-silence end-of-speech threshold (toggle mode).
    pub silence_ms: u64,
    /// Language for speech-to-text (whisper supports multiple languages)
    /// Use "auto" for automatic language detection, or specific language code like "en", "hi", "ta", "te", etc.
    pub stt_language: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Models {
    pub reasoning_tier: String, // "3b" | "8b"
    pub keep_loaded: bool,
    pub unload_idle_minutes: u32,
    pub gpu_layers_override: Option<u32>,
    pub context_size: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Privacy {
    pub screen_capture_enabled: bool,
    pub conversation_history_enabled: bool,
    pub analytics_enabled: bool,
    pub crash_reports_enabled: bool,
}

/// Realtime screen-watching behaviour (Smart Vision Plan §4).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Vision {
    /// Watch mode applied on launch: "off" | "proactive" | "narrate".
    /// Changed at runtime by voice ("keep an eye out" / "narrate my screen" /
    /// "stop watching").
    pub watch_mode: String,
    /// Seconds between peripheral-vision samples (the ambient poll cadence).
    pub poll_interval_secs: u32,
    /// Minimum seconds between spoken narrations in narrate mode (LLaVA is slow,
    /// so we rate-limit to avoid talking over ourselves).
    pub narrate_min_gap_secs: u32,
    /// Minimum seconds between proactive alerts (errors/dialogs) so JARVIS
    /// doesn't nag every few seconds.
    pub proactive_alert_gap_secs: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Appearance {
    pub orb_size_px: u32,
    pub orb_position: String,
    pub show_on_all_desktops: bool,
    pub transient_mode: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Plugins {
    pub enabled: bool,
    pub trusted_plugins: Vec<String>,
    pub blocked_plugins: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Advanced {
    pub dashboard_port: u16,
    pub log_level: String,
    pub model_storage_path: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            config_version: CONFIG_VERSION,
            activation: Activation::default(),
            voice: Voice::default(),
            models: Models::default(),
            privacy: Privacy::default(),
            vision: Vision::default(),
            appearance: Appearance::default(),
            plugins: Plugins::default(),
            advanced: Advanced::default(),
        }
    }
}

impl Default for Activation {
    fn default() -> Self {
        Activation {
            hotkey: "Ctrl+Alt+Space".into(),
            wake_word_enabled: false,
            wake_word: "jarvis".into(),
            sleep_timer_seconds: 600,
            push_to_talk_mode: false,
            triple_press_window_ms: 600,
        }
    }
}

impl Default for Voice {
    fn default() -> Self {
        Voice {
            stt_provider: "whisper".into(),
            stt_model: "small".into(),
            tts_provider: "piper".into(),
            tts_voice: "en_GB-alan-medium".into(),
            tts_speed: 1.0,
            system_tts_fallback: true,
            silence_ms: 1500,
            stt_language: "auto".into(),
        }
    }
}

impl Default for Models {
    fn default() -> Self {
        Models {
            reasoning_tier: "3b".into(),
            keep_loaded: false,
            unload_idle_minutes: 10,
            gpu_layers_override: None,
            context_size: 8192,
        }
    }
}

impl Default for Privacy {
    fn default() -> Self {
        Privacy {
            screen_capture_enabled: true,
            conversation_history_enabled: true,
            analytics_enabled: false,
            crash_reports_enabled: true,
        }
    }
}

impl Default for Vision {
    fn default() -> Self {
        Vision {
            watch_mode: "off".into(),
            poll_interval_secs: 1,
            narrate_min_gap_secs: 8,
            proactive_alert_gap_secs: 60,
        }
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Appearance {
            orb_size_px: 88,
            orb_position: "top-right".into(),
            show_on_all_desktops: true,
            transient_mode: false,
        }
    }
}

impl Default for Plugins {
    fn default() -> Self {
        Plugins {
            enabled: true,
            trusted_plugins: vec![],
            blocked_plugins: vec![],
        }
    }
}

impl Default for Advanced {
    fn default() -> Self {
        Advanced {
            dashboard_port: 54321,
            log_level: "info".into(),
            model_storage_path: None,
        }
    }
}

impl Settings {
    /// Per-OS config file path. macOS: ~/Library/Jarvis/config.json,
    /// Windows: %APPDATA%/Jarvis/config.json, Linux: ~/.config/jarvis/config.json.
    pub fn config_path() -> PathBuf {
        crate::platform::config_dir().join("config.json")
    }

    /// Load + validate from disk. Missing file → defaults (written back).
    /// Corrupt JSON or bad version → reset to defaults (with a warning).
    pub fn load() -> Self {
        let path = Self::config_path();
        match std::fs::read_to_string(&path) {
            Ok(raw) => Self::from_json_str(&raw).unwrap_or_else(|e| {
                tracing::warn!(error = %e, "config invalid; resetting to defaults");
                Settings::default()
            }),
            Err(_) => {
                let s = Settings::default();
                let _ = s.save();
                s
            }
        }
    }

    /// Parse + migrate + validate a settings JSON string.
    pub fn from_json_str(raw: &str) -> Result<Self> {
        let mut value: serde_json::Value = serde_json::from_str(raw)?;
        Self::migrate(&mut value);
        // serde(default) fills any missing keys; unknown keys are ignored (warned below).
        if let Some(obj) = value.as_object() {
            for key in obj.keys() {
                if !KNOWN_TOP_KEYS.contains(&key.as_str()) {
                    tracing::warn!("unknown config key ignored: {key}");
                }
            }
        }
        let mut s: Settings = serde_json::from_value(value)?;
        s.clamp();
        Ok(s)
    }

    /// Forward migration. v0/unknown → reset version to current.
    fn migrate(value: &mut serde_json::Value) {
        let ver = value.get("config_version").and_then(|v| v.as_u64()).unwrap_or(0);
        if ver == 0 || ver > CONFIG_VERSION as u64 {
            tracing::warn!("config_version {ver} unsupported; migrating to {CONFIG_VERSION}");
            if let Some(obj) = value.as_object_mut() {
                obj.insert("config_version".into(), serde_json::json!(CONFIG_VERSION));
            }
        }
    }

    /// Enforce numeric ranges; reset out-of-range values to defaults.
    pub fn clamp(&mut self) {
        let d = Settings::default();
        if !(0.5..=2.0).contains(&self.voice.tts_speed) {
            self.voice.tts_speed = d.voice.tts_speed;
        }
        if !matches!(self.models.reasoning_tier.as_str(), "3b" | "8b") {
            self.models.reasoning_tier = d.models.reasoning_tier.clone();
        }
        if self.models.context_size < 2048 {
            self.models.context_size = 8192; // plan: 8192 minimum floor
        }
        if !matches!(self.voice.stt_model.as_str(), "tiny" | "small") {
            // Upgrade "base" → "small" for existing users; reject anything else.
            self.voice.stt_model = d.voice.stt_model.clone();
        }
        if self.appearance.orb_size_px < 64 || self.appearance.orb_size_px > 256 {
            self.appearance.orb_size_px = d.appearance.orb_size_px;
        }
        if self.activation.sleep_timer_seconds < 30 {
            self.activation.sleep_timer_seconds = d.activation.sleep_timer_seconds;
        }
        if !matches!(self.vision.watch_mode.as_str(), "off" | "proactive" | "narrate") {
            self.vision.watch_mode = d.vision.watch_mode.clone();
        }
        self.vision.poll_interval_secs = self.vision.poll_interval_secs.clamp(1, 10);
        self.vision.narrate_min_gap_secs = self.vision.narrate_min_gap_secs.clamp(3, 120);
        self.vision.proactive_alert_gap_secs =
            self.vision.proactive_alert_gap_secs.clamp(15, 600);
        if !matches!(
            self.advanced.log_level.as_str(),
            "trace" | "debug" | "info" | "warn" | "error"
        ) {
            self.advanced.log_level = d.advanced.log_level.clone();
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)?;
        Ok(())
    }
}

const KNOWN_TOP_KEYS: &[&str] = &[
    "config_version",
    "activation",
    "voice",
    "models",
    "privacy",
    "vision",
    "appearance",
    "plugins",
    "advanced",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_roundtrip() {
        let s = Settings::default();
        let json = serde_json::to_string(&s).unwrap();
        let back = Settings::from_json_str(&json).unwrap();
        assert_eq!(s, back);
    }

    #[test]
    fn missing_keys_filled_from_defaults() {
        let s = Settings::from_json_str(r#"{"config_version":1}"#).unwrap();
        assert_eq!(s.activation.hotkey, "Ctrl+Alt+Space");
        assert_eq!(s.models.context_size, 8192);
    }

    #[test]
    fn out_of_range_values_reset() {
        let s = Settings::from_json_str(
            r#"{"config_version":1,"voice":{"tts_speed":9.0,"stt_model":"huge"},"models":{"context_size":512,"reasoning_tier":"99b"}}"#,
        )
        .unwrap();
        assert_eq!(s.voice.tts_speed, 1.0);
        assert_eq!(s.voice.stt_model, "small");
        assert_eq!(s.models.context_size, 8192);
        assert_eq!(s.models.reasoning_tier, "3b");
    }

    #[test]
    fn bad_version_migrates() {
        let s = Settings::from_json_str(r#"{"config_version":999}"#).unwrap();
        assert_eq!(s.config_version, CONFIG_VERSION);
    }

    #[test]
    fn unknown_keys_ignored_not_fatal() {
        let s = Settings::from_json_str(r#"{"config_version":1,"bogus":true}"#).unwrap();
        assert_eq!(s.config_version, 1);
    }

    #[test]
    fn malformed_json_is_error_not_panic() {
        // A corrupt config file must surface as Err so `load()` can fall back to
        // defaults rather than crashing on startup.
        assert!(Settings::from_json_str("not valid json {{{").is_err());
        assert!(Settings::from_json_str("").is_err());
    }
}
