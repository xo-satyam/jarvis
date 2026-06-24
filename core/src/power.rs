//! Battery & power state machine (Spec B, Plan §16).
//!
//! Five tiers gate model tier / STT / TTS / orb animation. Transitions never
//! abort mid-response (the manager checks state only between interactions).
//! User overrides: "full power" / "conserve battery".

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PowerTier {
    Full,     // AC + >20%
    Normal,   // battery >20%
    Conserve, // 10–20%
    Low,      // 5–10%
    Critical, // <5%
}

/// Capability profile derived from the current tier (Spec B table).
#[derive(Debug, Clone, PartialEq)]
pub struct PowerProfile {
    pub tier: PowerTier,
    pub model_tier: Option<&'static str>, // "8b" | "3b" | None (unloaded)
    pub stt_model: &'static str,
    pub use_system_tts: bool,
    pub tts_enabled: bool,
    pub orb_animation: &'static str, // "full" | "dim" | "static" | "hidden"
    pub notice: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Override {
    None,
    FullPower,
    Conserve,
}

pub struct PowerManager {
    pub user_override: Override,
}

impl Default for PowerManager {
    fn default() -> Self {
        PowerManager { user_override: Override::None }
    }
}

impl PowerManager {
    /// Resolve the current tier from battery %, AC state, and any override.
    pub fn tier(&self, battery_pct: u8, on_ac: bool) -> PowerTier {
        match self.user_override {
            Override::FullPower => return PowerTier::Full,
            Override::Conserve => return PowerTier::Conserve,
            Override::None => {}
        }
        if battery_pct < 5 {
            PowerTier::Critical
        } else if battery_pct < 10 {
            PowerTier::Low
        } else if battery_pct < 20 {
            PowerTier::Conserve
        } else if on_ac {
            PowerTier::Full
        } else {
            PowerTier::Normal
        }
    }

    pub fn profile(&self, battery_pct: u8, on_ac: bool) -> PowerProfile {
        let tier = self.tier(battery_pct, on_ac);
        match tier {
            PowerTier::Full => PowerProfile {
                tier,
                model_tier: Some("8b"),
                stt_model: "small",
                use_system_tts: false,
                tts_enabled: true,
                orb_animation: "full",
                notice: None,
            },
            PowerTier::Normal => PowerProfile {
                tier,
                model_tier: Some("3b"),
                stt_model: "base",
                use_system_tts: false,
                tts_enabled: true,
                orb_animation: "full",
                notice: None,
            },
            PowerTier::Conserve => PowerProfile {
                tier,
                model_tier: None,
                stt_model: "tiny",
                use_system_tts: true,
                tts_enabled: true,
                orb_animation: "dim",
                notice: Some("Battery conserving, sir."),
            },
            PowerTier::Low => PowerProfile {
                tier,
                model_tier: None,
                stt_model: "tiny",
                use_system_tts: true,
                tts_enabled: true,
                orb_animation: "static",
                notice: Some("Battery low, sir. Text responses only soon."),
            },
            PowerTier::Critical => PowerProfile {
                tier,
                model_tier: None,
                stt_model: "tiny",
                use_system_tts: false,
                tts_enabled: false,
                orb_animation: "hidden",
                notice: Some("Battery critical. Text mode only."),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers_by_battery() {
        let p = PowerManager::default();
        assert_eq!(p.tier(100, true), PowerTier::Full);
        assert_eq!(p.tier(50, false), PowerTier::Normal);
        assert_eq!(p.tier(15, false), PowerTier::Conserve);
        assert_eq!(p.tier(7, false), PowerTier::Low);
        assert_eq!(p.tier(3, false), PowerTier::Critical);
    }

    #[test]
    fn override_full_power_wins() {
        let p = PowerManager { user_override: Override::FullPower };
        assert_eq!(p.tier(3, false), PowerTier::Full);
    }

    #[test]
    fn critical_disables_tts() {
        let p = PowerManager::default();
        let prof = p.profile(2, false);
        assert!(!prof.tts_enabled);
        assert_eq!(prof.orb_animation, "hidden");
    }

    #[test]
    fn full_uses_8b_and_piper() {
        let p = PowerManager::default();
        let prof = p.profile(90, true);
        assert_eq!(prof.model_tier, Some("8b"));
        assert!(!prof.use_system_tts);
    }
}
