//! Orb state machine (Plan §10.2, §1.3).
//!
//! HIDDEN → LISTENING → THINKING → EXECUTING → SPEAKING → AWAKE → HIDDEN
//! plus CANCELLED / INTERRUPTED / ERROR / SUCCESS transient states. Each state
//! carries an accessibility label (announced via ARIA live region in the orb).

use serde::{Deserialize, Serialize};

/// Discriminant name of an orb state — this is the tiny payload emitted to the
/// webview (the plan mandates state events be a variant name, not a state dump).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrbStateName {
    Hidden,
    Awake,
    Listening,
    Thinking,
    Executing,
    Speaking,
    Success,
    Error,
    Cancelled,
}

/// Full orb state including any payload the webview needs to render.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum OrbState {
    Hidden,
    Awake,
    Listening { level: f32 },
    Thinking,
    Executing { step: u32, total: u32 },
    Speaking,
    Success,
    Error { message: String },
    Cancelled,
}

impl OrbState {
    pub fn name(&self) -> OrbStateName {
        match self {
            OrbState::Hidden => OrbStateName::Hidden,
            OrbState::Awake => OrbStateName::Awake,
            OrbState::Listening { .. } => OrbStateName::Listening,
            OrbState::Thinking => OrbStateName::Thinking,
            OrbState::Executing { .. } => OrbStateName::Executing,
            OrbState::Speaking => OrbStateName::Speaking,
            OrbState::Success => OrbStateName::Success,
            OrbState::Error { .. } => OrbStateName::Error,
            OrbState::Cancelled => OrbStateName::Cancelled,
        }
    }

    /// Accessibility label (Plan §10.2). Announced via ARIA live region.
    pub fn aria_label(&self) -> String {
        match self {
            OrbState::Hidden => "JARVIS is sleeping".into(),
            OrbState::Awake => "JARVIS is awake and waiting".into(),
            OrbState::Listening { .. } => "JARVIS is listening".into(),
            OrbState::Thinking => "JARVIS is thinking".into(),
            OrbState::Executing { step, total } => {
                format!("JARVIS is executing step {step} of {total}")
            }
            OrbState::Speaking => "JARVIS is speaking".into(),
            OrbState::Success => "Command completed successfully".into(),
            OrbState::Error { message } => format!("Error: {message}"),
            OrbState::Cancelled => "Cancelled".into(),
        }
    }

    /// Validate a transition. Returns true if `next` may follow `self`.
    ///
    /// Models the diagram in Plan §1.3: the happy path plus the universal
    /// escape hatches (any state → CANCELLED/ERROR; new hotkey → LISTENING).
    pub fn can_transition_to(&self, next: &OrbState) -> bool {
        use OrbStateName::*;
        let (from, to) = (self.name(), next.name());
        // Universal transitions allowed from any state.
        match to {
            Cancelled | Error => return true,
            // A new activation (hotkey) interrupts anything back to listening.
            Listening => return true,
            _ => {}
        }
        matches!(
            (from, to),
            (Hidden, Awake)
                | (Awake, Thinking)
                | (Awake, Hidden)
                | (Listening, Thinking)
                | (Listening, Awake)
                | (Thinking, Executing)
                | (Thinking, Speaking)
                | (Thinking, Awake)
                | (Executing, Speaking)
                | (Executing, Success)
                | (Speaking, Awake)
                | (Speaking, Success)
                | (Success, Awake)
                | (Success, Hidden)
                | (Error, Awake)
                | (Cancelled, Awake)
                | (Awake, Awake)
        )
    }
}

impl Default for OrbState {
    fn default() -> Self {
        OrbState::Hidden
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_labels_present() {
        for s in [
            OrbState::Hidden,
            OrbState::Awake,
            OrbState::Listening { level: 0.3 },
            OrbState::Thinking,
            OrbState::Executing { step: 1, total: 3 },
            OrbState::Speaking,
            OrbState::Success,
            OrbState::Error { message: "x".into() },
            OrbState::Cancelled,
        ] {
            assert!(!s.aria_label().is_empty());
            let _ = s.name();
        }
    }

    #[test]
    fn executing_label_counts_steps() {
        let s = OrbState::Executing { step: 2, total: 5 };
        assert_eq!(s.aria_label(), "JARVIS is executing step 2 of 5");
    }

    #[test]
    fn happy_path_transitions_valid() {
        assert!(OrbState::Hidden.can_transition_to(&OrbState::Awake));
        assert!(OrbState::Thinking.can_transition_to(&OrbState::Executing { step: 1, total: 1 }));
        assert!(OrbState::Speaking.can_transition_to(&OrbState::Awake));
    }

    #[test]
    fn cancel_and_error_always_allowed() {
        assert!(OrbState::Executing { step: 1, total: 2 }
            .can_transition_to(&OrbState::Cancelled));
        assert!(OrbState::Thinking.can_transition_to(&OrbState::Error { message: "e".into() }));
    }

    #[test]
    fn nonsense_transition_rejected() {
        // Hidden cannot jump straight to Speaking.
        assert!(!OrbState::Hidden.can_transition_to(&OrbState::Speaking));
    }
}
