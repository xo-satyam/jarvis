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
    /// Proactive watching — speak up only on errors/dialogs.
    WatchScreen,
    /// Live narration — describe the screen aloud as it changes.
    NarrateScreen,
    StopWatching,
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
        // NB: matched against normalize() output — fillers like "an"/"the" are
        // already stripped ("keep an eye on my screen" → "keep eye on my screen").
        "keep eye on my screen" | "keep eye on screen" | "watch my screen"
        | "watch screen" | "keep watching" | "keep eye out"
        | "keep eye on things" | "watch out for me" => {
            Some(ControlIntent::WatchScreen)
        }
        // Live narration — distinct verb so it doesn't collide with the
        // one-shot "describe my screen" vision command.
        "narrate my screen" | "narrate screen" | "narrate" | "keep narrating"
        | "start narrating" | "narrate everything" | "live narration"
        | "narrate what you see" => Some(ControlIntent::NarrateScreen),
        "stop watching" | "stop watching my screen" | "stop looking"
        | "look away" | "stop watching screen" | "stop narrating"
        | "stop the narration" | "quiet down" => Some(ControlIntent::StopWatching),
        _ => None,
    }
}

/// Keyword-based intent matcher for natural voice phrasing. Runs after exact
/// reflex misses, before falling to the LLM. Maps loose utterances onto the
/// same tool commands so JARVIS actually *does* something.
fn fuzzy_intent(raw: &str) -> Option<ReflexAction> {
    let n = normalize::normalize_keep_args(raw); // lowercase, apostrophes dropped
    let has = |w: &str| n.contains(w);

    // ---- Vision (eyes) intents take priority over general ones ----
    // Errors first — most specific cue, answered by the OCR fast path.
    if has("this error") || has("the error") || has("explain this error")
        || has("read the error") || has("whats wrong") || has("what error")
        || has("error mean")
    {
        return Some(ReflexAction::Fixed("vision.screen_error"));
    }
    // Active app/window — OS API, no capture.
    if has("what app") || has("which app") || has("what window") || has("current app")
        || has("whats in focus") || has("app is this")
    {
        return Some(ReflexAction::Fixed("vision.active_app"));
    }
    // Read-aloud of OCR'd text (fast path, no model): explicit "read the …".
    if has("read my screen") || has("read the screen") || has("read this page")
        || has("read the page") || has("read everything") || has("what does this say")
    {
        return Some(ReflexAction::Fixed("vision.screen_text"));
    }
    // Read the current selection (clipboard copy, no capture).
    if has("read that") || has("read this") || has("read it") || has("read selection")
        || has("read the selected") || has("read aloud") || has("what did i select")
        || has("read out")
    {
        return Some(ReflexAction::Fixed("vision.read_selection"));
    }
    // Deep understanding → vision brain (LLaVA). Pass the full question through.
    if has("on my screen") || has("on the screen") || has("on screen")
        || has("describe my screen") || has("describe this") || has("describe the")
        || has("see my screen") || has("look at my screen") || has("whats on screen")
        || has("find the") || has("where is the") || has("explain this chart")
        || has("explain this graph") || has("what does this") || has("what am i looking at")
        || has("what is this image") || has("whats this image")
    {
        return Some(ReflexAction::Param { command: "vision.describe", arg: raw.trim().to_string() });
    }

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
    // Research commands (catch patterns that don't start with "research" prefix).
    if has("explain this") || has("explain that")
        || has("tell me more about this") || has("tell me more about that")
        || has("find out more about") || has("what does this mean")
        || has("look at this and research")
    {
        return Some(ReflexAction::Param { command: "research.run", arg: raw.trim().to_string() });
    }
    // Search selected text in browser.
    if has("search about this") || has("search this") || has("search about that")
        || has("research this") || has("research about this")
        || has("google this") || has("look this up")
        || has("research it") || has("research that")
        || has("research about it") || has("research about that")
        || has("research on it") || has("research on this")
        || has("search about it") || has("search about on")
    {
        return Some(ReflexAction::Fixed("web.search_selected"));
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
        // Error questions take the OCR fast path (capture → classify → explain).
        assert!(matches!(
            r.route("what does this error mean"),
            Route::Reflex(ReflexAction::Fixed("vision.screen_error"))
        ));
        // Deep-understanding questions hit the vision brain (LLaVA).
        assert!(matches!(
            r.route("whats on my screen"),
            Route::Reflex(ReflexAction::Param { command: "vision.describe", .. })
        ));
        // A bare screen cue with no reflex match still routes to the vision pipeline.
        assert!(matches!(r.route("what is this"), Route::Vision { .. }));
    }

    #[test]
    fn ambient_watch_toggles_route_to_control() {
        let r = Router::new();
        // "an" is a filler word — normalize strips it, so the control arm must
        // match the stripped form. Regression guard for the routing bug.
        assert_eq!(
            r.route("keep an eye on my screen"),
            Route::Control(ControlIntent::WatchScreen)
        );
        assert_eq!(r.route("watch my screen"), Route::Control(ControlIntent::WatchScreen));
        assert_eq!(r.route("stop watching"), Route::Control(ControlIntent::StopWatching));
        assert_eq!(r.route("look away"), Route::Control(ControlIntent::StopWatching));
    }

    #[test]
    fn narrate_routes_to_control_not_oneshot_describe() {
        let r = Router::new();
        assert_eq!(r.route("narrate my screen"), Route::Control(ControlIntent::NarrateScreen));
        assert_eq!(r.route("start narrating"), Route::Control(ControlIntent::NarrateScreen));
        assert_eq!(r.route("stop narrating"), Route::Control(ControlIntent::StopWatching));
        // The one-shot describe must still reach the vision brain, not narration.
        assert!(matches!(
            r.route("describe my screen"),
            Route::Reflex(ReflexAction::Param { command: "vision.describe", .. })
        ));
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
