//! Reflex engine — Layer 1 of the hybrid intelligence (Plan §3.1).
//!
//! Pre-compiled map: normalized text → action. No LLM, no GPU, no allocation in
//! the hot path beyond the lookup. Two-phase match: exact first, then
//! longest-prefix parameterized match. 60–70% of daily interactions are reflex.

use std::collections::HashMap;

use super::normalize::{normalize, normalize_keep_args};

/// A reflex action — what the engine resolves an utterance to. The tool engine
/// executes it; the reflex layer never touches the OS directly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReflexAction {
    /// A fixed command with no argument (e.g. `copy`, `volume_up`).
    Fixed(&'static str),
    /// A parameterized command carrying the trailing argument (e.g.
    /// `open` with "google chrome", `type` with "hello world").
    Param { command: &'static str, arg: String },
}

impl ReflexAction {
    pub fn command(&self) -> &str {
        match self {
            ReflexAction::Fixed(c) => c,
            ReflexAction::Param { command, .. } => command,
        }
    }
    pub fn arg(&self) -> Option<&str> {
        match self {
            ReflexAction::Fixed(_) => None,
            ReflexAction::Param { arg, .. } => Some(arg),
        }
    }
}

/// Parameterized prefix → command name. Longest prefix wins.
const PARAM_PREFIXES: &[(&str, &str)] = &[
    ("open", "app.launch"),
    ("launch", "app.launch"),
    ("type", "input.type"),
    ("weather in", "web.weather"),
    ("weather for", "web.weather"),
    ("weather", "web.weather"),
    ("search about", "web.search_selected"),
    ("deep dive into", "research.run"),
    ("deep dive", "research.run"),
    ("research about", "research.run"),
    ("research on", "research.run"),
    ("research", "research.run"),
    ("tell me more about", "research.run"),
    ("tell me about", "research.run"),
    ("search for", "web.search"),
    ("search", "web.search"),
    ("google", "web.search"),
];

/// Prefixes for which an empty argument is still valid (e.g. bare "weather"
/// auto-detects location). Other prefixes require an argument.
const PARAM_ALLOW_EMPTY: &[&str] = &["web.weather"];

pub struct ReflexEngine {
    exact: HashMap<&'static str, &'static str>,
}

impl Default for ReflexEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl ReflexEngine {
    /// Build the pre-compiled table. ≥15 commands per Plan Phase 1 Week 7.
    pub fn new() -> Self {
        let mut exact = HashMap::new();
        // Each canonical phrase maps to a tool command. Synonyms collapse to
        // the same command. Phrases are pre-normalized (see normalize()).
        let entries: &[(&str, &str)] = &[
            ("copy", "input.copy"),
            ("paste", "input.paste"),
            ("cut", "input.cut"),
            ("undo", "input.undo"),
            ("redo", "input.redo"),
            ("select all", "input.select_all"),
            ("press enter", "input.enter"),
            ("enter", "input.enter"),
            ("volume up", "system.volume_up"),
            ("turn up volume", "system.volume_up"),
            ("volume down", "system.volume_down"),
            ("turn down volume", "system.volume_down"),
            ("mute", "system.mute"),
            ("what time is it", "system.time"),
            ("what time", "system.time"),
            ("time", "system.time"),
            ("what is the date", "system.date"),
            ("what date", "system.date"),
            ("date", "system.date"),
            ("play", "media.play"),
            ("pause", "media.pause"),
            ("play pause", "media.playpause"),
            ("next track", "media.next"),
            ("previous track", "media.prev"),
            ("scroll up", "input.scroll_up"),
            ("scroll down", "input.scroll_down"),
            ("next tab", "input.next_tab"),
            ("previous tab", "input.prev_tab"),
            ("maximize", "window.maximize"),
            ("maximise", "window.maximize"),
            ("minimize", "window.minimize"),
            ("minimise", "window.minimize"),
            ("battery", "system.battery"),
            ("battery level", "system.battery"),
            ("how much battery", "system.battery"),
            ("weather", "web.weather"),
            ("whats weather", "web.weather"),
            ("what is weather", "web.weather"),
            ("hows weather", "web.weather"),
            ("how is weather", "web.weather"),
            ("whats weather like", "web.weather"),
            ("weather like", "web.weather"),
            ("whats weather today", "web.weather"),
            ("weather today", "web.weather"),
            ("forecast", "web.weather"),
            ("google this", "web.search_selected"),
            ("google that", "web.search_selected"),
            ("search this", "web.search_selected"),
            ("search that", "web.search_selected"),
        ];
        for (k, v) in entries {
            exact.insert(*k, *v);
        }
        ReflexEngine { exact }
    }

    /// Number of distinct commands registered (for the build-time ≥15 check).
    pub fn command_count(&self) -> usize {
        self.exact.values().collect::<std::collections::HashSet<_>>().len()
    }

    /// Resolve an utterance. Phase 1: exact match on filler-stripped text.
    /// Phase 2: longest-prefix parameterized match on filler-light text.
    /// Returns None if nothing matches → caller escalates to Layer 2 (LLM).
    pub fn resolve(&self, raw: &str) -> Option<ReflexAction> {
        // Phase 1 — exact.
        let norm = normalize(raw);
        if let Some(cmd) = self.exact.get(norm.as_str()) {
            return Some(ReflexAction::Fixed(cmd));
        }

        // Phase 2 — parameterized longest-prefix. Use the arg-preserving
        // normalizer so the argument keeps its words.
        let kept = normalize_keep_args(raw);
        let mut best: Option<(&str, &str, usize)> = None; // (prefix, cmd, len)
        for (prefix, cmd) in PARAM_PREFIXES {
            if let Some(rest) = kept.strip_prefix(prefix) {
                // require a word boundary after the prefix
                if rest.is_empty() || rest.starts_with(' ') {
                    let len = prefix.len();
                    if best.map(|(_, _, l)| len > l).unwrap_or(true) {
                        best = Some((prefix, cmd, len));
                    }
                }
            }
        }
        if let Some((prefix, cmd, _)) = best {
            let mut arg = kept[prefix.len()..].trim().to_string();
            // Drop trailing politeness/fillers ("open safari for me" → "safari")
            // for everything except literal typing, which must stay verbatim.
            if cmd != "input.type" {
                arg = strip_trailing_fillers(&arg);
            }
            if arg.is_empty() && !PARAM_ALLOW_EMPTY.contains(&cmd) {
                return None; // "open" with no target → let LLM ask
            }
            return Some(ReflexAction::Param { command: cmd, arg });
        }
        None
    }
}

/// Remove trailing filler words that aren't part of the real argument.
fn strip_trailing_fillers(s: &str) -> String {
    const STOP: &[&str] = &["for", "me", "please", "now", "right", "today", "currently"];
    let mut words: Vec<&str> = s.split_whitespace().collect();
    while let Some(last) = words.last() {
        if STOP.contains(last) {
            words.pop();
        } else {
            break;
        }
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_at_least_15_commands() {
        assert!(ReflexEngine::new().command_count() >= 15);
    }

    #[test]
    fn exact_match_basic() {
        let e = ReflexEngine::new();
        assert_eq!(e.resolve("copy").unwrap().command(), "input.copy");
        assert_eq!(e.resolve("What time is it?").unwrap().command(), "system.time");
        assert_eq!(e.resolve("please mute").unwrap().command(), "system.mute");
    }

    #[test]
    fn synonyms_collapse() {
        let e = ReflexEngine::new();
        assert_eq!(e.resolve("volume up").unwrap().command(), "system.volume_up");
        assert_eq!(e.resolve("turn up the volume").unwrap().command(), "system.volume_up");
    }

    #[test]
    fn parameterized_open() {
        let e = ReflexEngine::new();
        let a = e.resolve("open Google Chrome").unwrap();
        assert_eq!(a.command(), "app.launch");
        assert_eq!(a.arg(), Some("google chrome"));
    }

    #[test]
    fn parameterized_type_preserves_text() {
        let e = ReflexEngine::new();
        let a = e.resolve("type hello world").unwrap();
        assert_eq!(a.command(), "input.type");
        assert_eq!(a.arg(), Some("hello world"));
    }

    #[test]
    fn longest_prefix_wins() {
        let e = ReflexEngine::new();
        // "search for cats" should bind "search for" not "search"
        let a = e.resolve("search for cats").unwrap();
        assert_eq!(a.arg(), Some("cats"));
    }

    #[test]
    fn weather_with_and_without_location() {
        let e = ReflexEngine::new();
        let a = e.resolve("weather in London").unwrap();
        assert_eq!(a.command(), "web.weather");
        assert_eq!(a.arg(), Some("london"));
        // bare "weather" is valid (auto-detect location); "weather <city>" too
        assert_eq!(e.resolve("weather").unwrap().command(), "web.weather");
        assert_eq!(e.resolve("what's the weather?").unwrap().command(), "web.weather");
        assert_eq!(e.resolve("weather tokyo").unwrap().arg(), Some("tokyo"));
    }

    #[test]
    fn no_match_escalates() {
        let e = ReflexEngine::new();
        assert!(e.resolve("explain quantum entanglement").is_none());
        assert!(e.resolve("open").is_none()); // missing arg
    }
}
