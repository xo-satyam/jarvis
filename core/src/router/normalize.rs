//! Text normalization for reflex matching (Plan §3.1).
//!
//! lowercase → strip punctuation → collapse whitespace → remove filler words.
//! Deterministic and allocation-light; runs on every utterance before matching.

/// Filler words removed before matching. Kept small & ordered for determinism.
const FILLERS: &[&str] = &[
    "please", "the", "a", "an", "could", "you", "would", "kindly", "just", "um",
    "uh", "like", "hey", "ok", "okay", "jarvis", "for", "me",
];

/// Normalize a raw utterance into a canonical command string.
pub fn normalize(input: &str) -> String {
    let lowered = input.to_lowercase();
    let cleaned: String = lowered
        .chars()
        // Drop apostrophes entirely so "what's" → "whats" (not "what s").
        .filter(|c| *c != '\'' && *c != '\u{2019}')
        .map(|c| if c.is_alphanumeric() || c.is_whitespace() { c } else { ' ' })
        .collect();
    let kept: Vec<&str> = cleaned
        .split_whitespace()
        .filter(|w| !FILLERS.contains(w))
        .collect();
    kept.join(" ")
}

/// Normalize but preserve a trailing argument span. Used by parameterized
/// reflex commands ("open <app>", "type <text>") where the argument must keep
/// its original words (e.g. an app name like "google chrome").
pub fn normalize_keep_args(input: &str) -> String {
    let lowered = input.trim().to_lowercase();
    let cleaned: String = lowered
        .chars()
        .filter(|c| *c != '\'' && *c != '\u{2019}')
        .map(|c| if c.is_alphanumeric() || c.is_whitespace() { c } else { ' ' })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowercases_and_strips_punct() {
        assert_eq!(normalize("What TIME is it?!"), "what time is it");
    }

    #[test]
    fn removes_fillers() {
        assert_eq!(normalize("Hey JARVIS, please copy the file"), "copy file");
    }

    #[test]
    fn collapses_whitespace() {
        assert_eq!(normalize("volume    up"), "volume up");
    }

    #[test]
    fn keep_args_preserves_words() {
        assert_eq!(normalize_keep_args("Open Google Chrome"), "open google chrome");
    }
}
