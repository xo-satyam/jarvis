//! Router — decides which intelligence layer handles an utterance (Plan §3).
//!
//! Layer 1 (reflex, <5ms) → Layer 2 (local LLM reasoning) → Layer 3 (agent
//! mode, opt-in). The router only *classifies*; execution is delegated.

pub mod normalize;
pub mod reflex;

pub use normalize::normalize;
pub use reflex::{ReflexAction, ReflexEngine};

/// Where an utterance is routed.
#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    /// Matched a reflex command — execute directly via the tool engine.
    Reflex(ReflexAction),
    /// No reflex match — hand to the reasoning LLM (Layer 2).
    Reason { prompt: String },
    /// Explicit agent-mode entry ("enter agent mode") — Layer 3.
    Agent { goal: String },
    /// A screen question — route to the vision pipeline.
    Vision { question: String },
    /// A control command (stop/cancel/never mind) handled by the manager.
    Control(ControlIntent),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlIntent {
    Cancel,
    Sleep,
    EnterAgentMode,
    ExitAgentMode,
    FullPower,
    ConserveBattery,
}

pub struct Router {
    reflex: ReflexEngine,
    agent_mode: bool,
}

impl Default for Router {
    fn default() -> Self {
        Self::new()
    }
}

impl Router {
    pub fn new() -> Self {
        Router {
            reflex: ReflexEngine::new(),
            agent_mode: false,
        }
    }

    pub fn set_agent_mode(&mut self, on: bool) {
        self.agent_mode = on;
    }
    pub fn agent_mode(&self) -> bool {
        self.agent_mode
    }

    /// Classify an utterance. Order: control words → reflex → vision cue →
    /// agent (if mode on) → reasoning fallback.
    pub fn route(&self, raw: &str) -> Route {
        let n = normalize(raw);

        // Control intents take priority — must work in any state.
        if let Some(ci) = control_intent(&n) {
            return Route::Control(ci);
        }

        // Layer 1 — reflex (exact + parameterized).
        if let Some(action) = self.reflex.resolve(raw) {
            return Route::Reflex(action);
        }
        // Layer 1b — fuzzy keyword intents for natural voice phrasing
        // ("how's the weather today", "what's the time right now").
        if let Some(action) = fuzzy_intent(raw) {
            return Route::Reflex(action);
        }

        // Screen/vision cues.
        if is_screen_question(&n) {
            return Route::Vision { question: raw.trim().to_string() };
        }

        // Layer 3 — agent mode (only when explicitly enabled).
        if self.agent_mode {
            return Route::Agent { goal: raw.trim().to_string() };
        }

        // Layer 2 — reasoning fallback.
        Route::Reason { prompt: raw.trim().to_string() }
    }

    pub fn reflex(&self) -> &ReflexEngine {
        &self.reflex
    }
}

fn control_intent(norm: &str) -> Option<ControlIntent> {
    match norm {
        "stop" | "never mind" | "nevermind" | "cancel" | "forget it" => Some(ControlIntent::Cancel),
        "go to sleep" | "sleep" | "go away" | "dismiss" => Some(ControlIntent::Sleep),
        "enter agent mode" | "agent mode" => Some(ControlIntent::EnterAgentMode),
        "exit agent mode" | "leave agent mode" => Some(ControlIntent::ExitAgentMode),
        "full power" => Some(ControlIntent::FullPower),
        "conserve battery" | "save battery" => Some(ControlIntent::ConserveBattery),
        _ => None,
    }
}

/// Keyword-based intent matcher for natural voice phrasing. Runs after exact
/// reflex misses, before falling to the LLM. Maps loose utterances onto the
/// same tool commands so JARVIS actually *does* something.
fn fuzzy_intent(raw: &str) -> Option<ReflexAction> {
    let n = normalize::normalize_keep_args(raw); // lowercase, apostrophes dropped
    let has = |w: &str| n.contains(w);

    if has("weather") || has("forecast") || has("temperature") {
        let loc = extract_location(&n);
        return Some(if loc.is_empty() {
            ReflexAction::Fixed("web.weather")
        } else {
            ReflexAction::Param { command: "web.weather", arg: loc }
        });
    }
    if has("time") {
        return Some(ReflexAction::Fixed("system.time"));
    }
    if has("what day") || has("date") || has("today") {
        return Some(ReflexAction::Fixed("system.date"));
    }
    if has("battery") || has("charge") {
        return Some(ReflexAction::Fixed("system.battery"));
    }
    if has("cpu") || has("memory") || has("ram") || has("system info") || has("how is my computer") {
        return Some(ReflexAction::Fixed("system.info"));
    }
    if has("mute") {
        return Some(ReflexAction::Fixed("system.mute"));
    }
    if has("volume up") || has("louder") || has("turn it up") || has("turn up") {
        return Some(ReflexAction::Fixed("system.volume_up"));
    }
    if has("volume down") || has("quieter") || has("turn it down") || has("turn down") {
        return Some(ReflexAction::Fixed("system.volume_down"));
    }
    // "open/launch <app>" embedded anywhere ("can you open safari").
    for marker in [" open ", " launch ", "open ", "launch "] {
        if let Some(idx) = n.find(marker) {
            let app = n[idx + marker.len()..].trim();
            let app = strip_trailing(app);
            if !app.is_empty() {
                return Some(ReflexAction::Param { command: "app.launch", arg: app });
            }
        }
    }
    None
}

/// Pull a location out of "... in <place>" / "... for <place>".
fn extract_location(n: &str) -> String {
    for marker in [" in ", " for "] {
        if let Some(idx) = n.find(marker) {
            return strip_trailing(n[idx + marker.len()..].trim());
        }
    }
    String::new()
}

/// Drop trailing filler words that confuse downstream tools.
fn strip_trailing(s: &str) -> String {
    const STOP: &[&str] = &["right", "now", "today", "please", "for", "me", "like", "currently"];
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

fn is_screen_question(norm: &str) -> bool {
    const CUES: &[&str] = &[
        "this error",
        "this screen",
        "whats this",
        "what is this",
        "on my screen",
        "what does this say",
        "read this",
        "explain this error",
    ];
    CUES.iter().any(|c| norm.contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflex_takes_priority() {
        let r = Router::new();
        assert!(matches!(r.route("copy"), Route::Reflex(_)));
    }

    #[test]
    fn control_words_route_to_control() {
        let r = Router::new();
        assert_eq!(r.route("stop"), Route::Control(ControlIntent::Cancel));
        assert_eq!(r.route("enter agent mode"), Route::Control(ControlIntent::EnterAgentMode));
    }

    #[test]
    fn screen_questions_route_to_vision() {
        let r = Router::new();
        assert!(matches!(r.route("what does this error mean"), Route::Vision { .. }));
    }

    #[test]
    fn unknown_falls_through_to_reason() {
        let r = Router::new();
        assert!(matches!(r.route("compare rust and go"), Route::Reason { .. }));
    }

    #[test]
    fn agent_mode_routes_to_agent() {
        let mut r = Router::new();
        r.set_agent_mode(true);
        assert!(matches!(r.route("organize my downloads and email a summary"), Route::Agent { .. }));
    }
}
