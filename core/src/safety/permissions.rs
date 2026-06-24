//! Permission engine (Plan §5).
//!
//! Risk levels + dynamic context modifiers + confirmation readback + HARD_BLOCK.
//! Every registered tool must have a permission entry (enforced by the tool
//! registry's build-time check).

use serde::{Deserialize, Serialize};

/// Base risk band (Plan §5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RiskBand {
    /// 0.00–0.39 — execute with no confirmation.
    Auto,
    /// 0.40–0.79 — confirm once per session.
    AskOnce,
    /// 0.80–0.99 — confirm every time.
    AlwaysAsk,
    /// 1.0 — never allowed.
    HardBlock,
}

impl RiskBand {
    pub fn from_score(score: f32) -> RiskBand {
        if score >= 1.0 {
            RiskBand::HardBlock
        } else if score >= 0.80 {
            RiskBand::AlwaysAsk
        } else if score >= 0.40 {
            RiskBand::AskOnce
        } else {
            RiskBand::Auto
        }
    }
}

/// Context that modifies base risk (Plan §5.2).
#[derive(Debug, Clone, Default)]
pub struct RiskContext {
    pub in_protected_dir: bool, // Desktop / Documents
    pub in_system_dir: bool,    // /System, /usr, C:\Windows
    pub git_uncommitted: bool,
    pub bulk_count: u32, // number of files affected
    pub from_untrusted: bool, // content crossed the trust boundary
}

/// A tool's declared base risk + whether it is destructive (needs rollback).
#[derive(Debug, Clone)]
pub struct ToolRisk {
    pub base: f32,
    pub destructive: bool,
}

/// The decision the engine returns for a requested action.
#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Allow,
    ConfirmOnce { readback: String },
    ConfirmAlways { readback: String },
    Block { reason: String },
}

pub struct PermissionEngine {
    /// Commands confirmed this session (AskOnce satisfied).
    session_confirmed: std::collections::HashSet<String>,
    /// Patterns that are HARD_BLOCK regardless of score (Plan §5.1).
    hard_blocks: Vec<&'static str>,
}

impl Default for PermissionEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PermissionEngine {
    pub fn new() -> Self {
        PermissionEngine {
            session_confirmed: Default::default(),
            hard_blocks: vec![
                "delete ~/Desktop/*",
                "delete ~/Documents/*",
                "rm -rf /",
                "rm -rf /*",
                "format",
            ],
        }
    }

    /// Compute the effective score after applying context modifiers, clamped.
    pub fn effective_score(&self, risk: &ToolRisk, ctx: &RiskContext) -> f32 {
        let mut s = risk.base;
        if ctx.in_protected_dir {
            s += 0.20;
        }
        if ctx.in_system_dir {
            s = 1.0; // system directory → maximum (Plan §5.2)
        }
        if ctx.git_uncommitted {
            s += 0.15;
        }
        if ctx.bulk_count >= 10 {
            s += 0.20;
        } else if ctx.bulk_count >= 3 {
            s += 0.10;
        }
        // Untrusted-origin content can only ever reach read-only tools; if it
        // somehow targets a destructive tool, force a block-level score.
        if ctx.from_untrusted && risk.destructive {
            s = 1.0;
        }
        s.clamp(0.0, 1.0)
    }

    /// Assess an action and return the gating decision.
    pub fn assess(
        &self,
        command: &str,
        target_summary: &str,
        risk: &ToolRisk,
        ctx: &RiskContext,
    ) -> Decision {
        // Literal HARD_BLOCK patterns first.
        let probe = format!("{command} {target_summary}").to_lowercase();
        for pat in &self.hard_blocks {
            if probe.contains(&pat.replace('*', "")) && probe.contains("delete")
                || probe.contains("rm -rf")
            {
                return Decision::Block {
                    reason: format!("'{}' is permanently disallowed for safety", pat),
                };
            }
        }

        let score = self.effective_score(risk, ctx);
        match RiskBand::from_score(score) {
            RiskBand::HardBlock => Decision::Block {
                reason: "this action is in the hard-block band".into(),
            },
            RiskBand::Auto => Decision::Allow,
            RiskBand::AskOnce => {
                if self.session_confirmed.contains(command) {
                    Decision::Allow
                } else {
                    Decision::ConfirmOnce {
                        readback: Self::readback(command, target_summary),
                    }
                }
            }
            RiskBand::AlwaysAsk => Decision::ConfirmAlways {
                readback: Self::readback(command, target_summary),
            },
        }
    }

    /// Record that the user confirmed an AskOnce command for this session.
    pub fn remember_confirmation(&mut self, command: &str) {
        self.session_confirmed.insert(command.to_string());
    }

    /// Confirmation readback (Plan §5.3): restate exactly what was understood.
    fn readback(command: &str, target: &str) -> String {
        format!("{command} — {target}. Is that right, sir?")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn risk(base: f32, destructive: bool) -> ToolRisk {
        ToolRisk { base, destructive }
    }

    #[test]
    fn bands_from_score() {
        assert_eq!(RiskBand::from_score(0.1), RiskBand::Auto);
        assert_eq!(RiskBand::from_score(0.5), RiskBand::AskOnce);
        assert_eq!(RiskBand::from_score(0.9), RiskBand::AlwaysAsk);
        assert_eq!(RiskBand::from_score(1.0), RiskBand::HardBlock);
    }

    #[test]
    fn auto_actions_allowed() {
        let e = PermissionEngine::new();
        let d = e.assess("system.time", "current time", &risk(0.0, false), &RiskContext::default());
        assert_eq!(d, Decision::Allow);
    }

    #[test]
    fn protected_dir_raises_risk() {
        let e = PermissionEngine::new();
        let ctx = RiskContext { in_protected_dir: true, ..Default::default() };
        // base 0.5 (AskOnce) + 0.2 = 0.7 still AskOnce, but bulk pushes to AlwaysAsk
        let s = e.effective_score(&risk(0.7, true), &ctx);
        assert!(s >= 0.8);
    }

    #[test]
    fn system_dir_is_maximum() {
        let e = PermissionEngine::new();
        let ctx = RiskContext { in_system_dir: true, ..Default::default() };
        assert_eq!(e.effective_score(&risk(0.1, false), &ctx), 1.0);
    }

    #[test]
    fn ask_once_remembered() {
        let mut e = PermissionEngine::new();
        let r = risk(0.5, false);
        let ctx = RiskContext::default();
        assert!(matches!(e.assess("move_file", "a→b", &r, &ctx), Decision::ConfirmOnce { .. }));
        e.remember_confirmation("move_file");
        assert_eq!(e.assess("move_file", "a→b", &r, &ctx), Decision::Allow);
    }

    #[test]
    fn always_ask_never_remembered() {
        let mut e = PermissionEngine::new();
        let r = risk(0.85, true);
        let ctx = RiskContext::default();
        e.remember_confirmation("delete_file");
        assert!(matches!(e.assess("delete_file", "x", &r, &ctx), Decision::ConfirmAlways { .. }));
    }

    #[test]
    fn hard_block_rm_rf() {
        let e = PermissionEngine::new();
        let d = e.assess("shell", "rm -rf /", &risk(0.5, true), &RiskContext::default());
        assert!(matches!(d, Decision::Block { .. }));
    }

    #[test]
    fn untrusted_destructive_blocked() {
        let e = PermissionEngine::new();
        let ctx = RiskContext { from_untrusted: true, ..Default::default() };
        let d = e.assess("delete_file", "tmp", &risk(0.3, true), &ctx);
        assert!(matches!(d, Decision::Block { .. }));
    }
}
