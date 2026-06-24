//! Personality engine (Plan §12).
//!
//! British-accented, calm, refined. Polite, professional, concise. Signature
//! phrases. Never "an error occurred"; never "I don't know" — offers to find
//! out. Adaptive formality based on context.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tone {
    /// Default — polite, professional, concise.
    Professional,
    /// Brief — user is in a hurry / terse.
    Concise,
    /// Warmer — casual context.
    Warm,
}

pub struct Personality {
    pub tone: Tone,
    pub address: String, // "sir" by default
}

impl Default for Personality {
    fn default() -> Self {
        Personality { tone: Tone::Professional, address: "sir".into() }
    }
}

impl Personality {
    /// Acknowledge a command before acting ("Right away, sir.").
    pub fn acknowledge(&self) -> String {
        match self.tone {
            Tone::Concise => "On it.".into(),
            Tone::Warm => format!("Of course, {}.", self.address),
            Tone::Professional => format!("Right away, {}.", self.address),
        }
    }

    /// Offer a suggestion ("Might I suggest...").
    pub fn suggest(&self, suggestion: &str) -> String {
        format!("Might I suggest {suggestion}")
    }

    /// Confirm completion.
    pub fn done(&self) -> String {
        match self.tone {
            Tone::Concise => "Done.".into(),
            _ => format!("I'll see to it immediately — done, {}.", self.address),
        }
    }

    /// Never "I don't know" — offer to find out (Plan §12).
    pub fn dont_know(&self, topic: &str) -> String {
        format!("I don't have that to hand, {}, but I can look into {topic} if you'd like.", self.address)
    }

    /// Adapt tone from a lightweight read of the user's utterance.
    pub fn adapt(&mut self, utterance: &str) {
        let u = utterance.to_lowercase();
        if u.contains("quick") || u.contains("hurry") || u.split_whitespace().count() <= 3 {
            self.tone = Tone::Concise;
        } else if u.contains("thanks") || u.contains("please") {
            self.tone = Tone::Warm;
        } else {
            self.tone = Tone::Professional;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_phrases_present() {
        let p = Personality::default();
        assert!(p.acknowledge().contains("Right away"));
        assert!(p.suggest("a coffee break").contains("Might I suggest"));
    }

    #[test]
    fn never_says_i_dont_know_flatly() {
        let p = Personality::default();
        let s = p.dont_know("the weather");
        assert!(s.contains("look into"));
    }

    #[test]
    fn adapts_to_terse_input() {
        let mut p = Personality::default();
        p.adapt("volume up");
        assert_eq!(p.tone, Tone::Concise);
    }
}
