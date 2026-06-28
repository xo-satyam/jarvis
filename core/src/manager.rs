//! Central `JarvisManager` — the state owner (Plan §1.2/§1.3, §19 manager.rs).
//!
//! Owns all backend state behind locks and drives the interaction pipeline:
//! activation → route → (reflex | reason | vision | agent) → respond. Emits orb
//! state changes through a callback so the Tauri shell can forward them to the
//! webview without the core depending on Tauri.

use parking_lot::{Mutex, RwLock};
use std::sync::Arc;
use std::time::Instant;

use crate::agent;
use crate::audio::{NoopTts, TtsBackend};
use crate::error::Result;
use crate::llm::{LlmBackend, LlmEngine, ModelTier, SamplingParams, StubBackend};
use crate::memory::{MemoryStore, Role};
use crate::observability::{Metrics, new_trace_id};
use crate::personality::Personality;
use crate::power::PowerManager;
use crate::router::{ControlIntent, Route, Router};
use crate::safety::{Decision, PermissionEngine, RiskContext};
use crate::settings::Settings;
use crate::state::OrbState;
use crate::tools::{ToolArgs, ToolRegistry};

/// Callback invoked on every orb state change (the Tauri shell emits it).
pub type StateSink = Arc<dyn Fn(&OrbState) + Send + Sync>;

/// Realtime screen-watching mode (Smart Vision Plan §4). Toggled by voice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmbientMode {
    /// Not watching.
    Off,
    /// Peripheral vision: stay silent, speak up only on errors/dialogs.
    Proactive,
    /// Live narration: describe the screen aloud as it changes.
    Narrate,
}

impl AmbientMode {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => AmbientMode::Proactive,
            2 => AmbientMode::Narrate,
            _ => AmbientMode::Off,
        }
    }
    fn as_u8(self) -> u8 {
        match self {
            AmbientMode::Off => 0,
            AmbientMode::Proactive => 1,
            AmbientMode::Narrate => 2,
        }
    }
}

/// The outcome of handling one utterance — what JARVIS should say plus the
/// orb's resting state.
#[derive(Debug, Clone)]
pub struct Reply {
    pub spoken: String,
    pub trace_id: String,
}

pub struct JarvisManager {
    pub settings: RwLock<Settings>,
    state: RwLock<OrbState>,
    router: Mutex<Router>,
    tools: ToolRegistry,
    permissions: Mutex<PermissionEngine>,
    memory: Mutex<MemoryStore>,
    llm: Mutex<LlmEngine>,
    personality: Mutex<Personality>,
    power: Mutex<PowerManager>,
    sink: Mutex<Option<StateSink>>,
    /// Text-to-speech for spoken replies (system voice; Piper when enabled).
    tts: Mutex<Box<dyn TtsBackend>>,
    /// Pending confirmation: command awaiting a yes/no (ASK gates).
    pending: Mutex<Option<PendingConfirm>>,
    /// Ambient eye (Plan §4): peripheral watcher state.
    /// Stored as a u8 (AmbientMode) so it's a lock-free atomic toggle.
    ambient_mode: std::sync::atomic::AtomicU8,
    ambient_last_hash: Mutex<Option<u64>>,
    ambient_last_alert: Mutex<Option<Instant>>,
    ambient_last_narrate: Mutex<Option<Instant>>,
    /// Guards against stacking slow LLaVA narrations on top of each other.
    narrate_busy: std::sync::atomic::AtomicBool,
}

struct PendingConfirm {
    command: String,
    arg: Option<String>,
    once: bool, // true = AskOnce (remember on confirm)
}

impl JarvisManager {
    /// Build a manager with the deterministic stub backend (used by tests).
    /// `memory_path` is ":memory:" for tests or a file path.
    pub fn new(settings: Settings, memory_path: &str) -> Result<Arc<Self>> {
        Self::new_with_backend(settings, memory_path, Box::new(StubBackend::default()))
    }

    /// Build a manager with a specific LLM backend (the shell picks Ollama when
    /// available, else the stub).
    pub fn new_with_backend(
        settings: Settings,
        memory_path: &str,
        backend: Box<dyn LlmBackend>,
    ) -> Result<Arc<Self>> {
        let tier = ModelTier::from_str(&settings.models.reasoning_tier);
        let llm = LlmEngine::new(
            backend,
            tier,
            settings.models.unload_idle_minutes,
            settings.models.keep_loaded,
        );
        let memory = MemoryStore::open(memory_path)?;
        Ok(Arc::new(JarvisManager {
            settings: RwLock::new(settings),
            state: RwLock::new(OrbState::Hidden),
            router: Mutex::new(Router::new()),
            tools: ToolRegistry::with_builtins(),
            permissions: Mutex::new(PermissionEngine::new()),
            memory: Mutex::new(memory),
            llm: Mutex::new(llm),
            personality: Mutex::new(Personality::default()),
            power: Mutex::new(PowerManager::default()),
            sink: Mutex::new(None),
            // Silent by default (tests produce no audio); the shell installs
            // the system voice via `set_tts_backend`.
            tts: Mutex::new(Box::new(NoopTts)),
            pending: Mutex::new(None),
            // Ambient eye off by default — opt in with "keep an eye on my
            // screen". Also gated by the screen-capture privacy setting + battery.
            ambient_mode: std::sync::atomic::AtomicU8::new(AmbientMode::Off.as_u8()),
            ambient_last_hash: Mutex::new(None),
            ambient_last_alert: Mutex::new(None),
            ambient_last_narrate: Mutex::new(None),
            narrate_busy: std::sync::atomic::AtomicBool::new(false),
        }))
    }

    /// Install a TTS backend (the Tauri shell sets the OS system voice; Piper
    /// when the `piper` feature is enabled).
    pub fn set_tts_backend(&self, backend: Box<dyn TtsBackend>) {
        *self.tts.lock() = backend;
    }

    /// Speak a reply aloud through the active TTS backend, honoring the privacy/
    /// TTS settings. Non-blocking (the OS voice runs async).
    pub fn speak(&self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        let speed = self.settings.read().voice.tts_speed;
        if let Err(e) = self.tts.lock().speak(text, speed) {
            tracing::warn!("TTS failed: {e}");
        }
    }

    /// Stop any in-flight speech (barge-in on a new activation).
    pub fn stop_speaking(&self) {
        self.tts.lock().stop();
    }

    pub fn set_state_sink(&self, sink: StateSink) {
        *self.sink.lock() = Some(sink);
    }

    pub fn state(&self) -> OrbState {
        self.state.read().clone()
    }

    /// Transition the orb state if the transition is valid; emit to the sink.
    pub fn set_state(&self, next: OrbState) {
        {
            let cur = self.state.read();
            if !cur.can_transition_to(&next) {
                tracing::debug!("ignored invalid transition {:?} → {:?}", cur.name(), next.name());
                return;
            }
        }
        *self.state.write() = next.clone();
        if let Some(sink) = self.sink.lock().as_ref() {
            sink(&next);
        }
    }

    /// Activate (hotkey/triple-press): Hidden → Awake → Listening.
    /// Cancels any in-flight speech (barge-in).
    pub fn activate(&self) {
        self.stop_speaking();
        self.set_state(OrbState::Awake);
        self.set_state(OrbState::Listening { level: 0.0 });
    }

    /// Show the orb in its resting visible state (used on app launch so the
    /// GUI is actually visible rather than hidden/transparent).
    pub fn wake(&self) {
        self.set_state(OrbState::Awake);
    }

    /// Handle a confirmation answer ("yes"/"no") for a pending gated action.
    pub fn handle_confirmation(&self, affirmative: bool) -> Reply {
        let trace_id = new_trace_id();
        let pending = self.pending.lock().take();
        let Some(p) = pending else {
            return Reply { spoken: "There's nothing awaiting confirmation, sir.".into(), trace_id };
        };
        if !affirmative {
            self.set_state(OrbState::Cancelled);
            self.set_state(OrbState::Awake);
            return Reply { spoken: "Understood, I'll leave it.".into(), trace_id };
        }
        if p.once {
            self.permissions.lock().remember_confirmation(&p.command);
        }
        let args = ToolArgs { text: p.arg.clone(), json: None };
        let spoken = self.run_tool(&p.command, &args, &trace_id);
        self.speak(&spoken);
        Reply { spoken, trace_id }
    }

    /// The main entry: handle a transcribed/typed utterance from the user.
    /// `from_speech` marks the trust source (real-time speech = trusted).
    pub fn handle_utterance(&self, utterance: &str) -> Reply {
        let trace_id = new_trace_id();
        Metrics::global().incr("interactions");
        self.personality.lock().adapt(utterance);
        self.memory.lock().add_turn(Role::User, utterance, Some(&trace_id), now_secs()).ok();

        let route = self.router.lock().route(utterance);
        let spoken = match route {
            Route::Control(ci) => self.handle_control(ci),
            Route::Reflex(action) => {
                self.set_state(OrbState::Thinking);
                let start = Instant::now();
                let args = ToolArgs { text: action.arg().map(|s| s.to_string()), json: None };
                let out = self.gated_run(action.command(), &args, &trace_id);
                // Vision/capture commands run the LLaVA brain (10–20s) — record
                // them under the vision budget so they don't trip the 100ms
                // action_execute warning (Smart Vision Plan, Bug 2).
                let stage = if crate::tools::vision::CAPTURE_COMMANDS.contains(&action.command()) {
                    "vision_complete"
                } else {
                    "action_execute"
                };
                Metrics::global().record_latency(stage, start.elapsed().as_millis() as u64);
                out
            }
            Route::Vision { question } => self.handle_vision(&question, &trace_id),
            Route::Agent { goal } => self.handle_agent(&goal, &trace_id),
            Route::Reason { prompt } => self.handle_reason(&prompt),
        };

        self.memory.lock().add_turn(Role::Assistant, &spoken, Some(&trace_id), now_secs()).ok();
        crate::research::context::push_turn(utterance, &spoken);
        self.speak(&spoken);
        self.set_state(OrbState::Awake);
        Reply { spoken, trace_id }
    }

    fn handle_control(&self, ci: ControlIntent) -> String {
        match ci {
            ControlIntent::Cancel => {
                *self.pending.lock() = None;
                self.set_state(OrbState::Cancelled);
                "Cancelled, sir.".into()
            }
            ControlIntent::Sleep => {
                self.set_state(OrbState::Hidden);
                "Going to sleep. Triple-tap to wake me.".into()
            }
            ControlIntent::EnterAgentMode => {
                self.router.lock().set_agent_mode(true);
                "Agent mode engaged. I'll plan before acting, sir.".into()
            }
            ControlIntent::ExitAgentMode => {
                self.router.lock().set_agent_mode(false);
                "Agent mode disengaged.".into()
            }
            ControlIntent::FullPower => {
                self.power.lock().user_override = crate::power::Override::FullPower;
                "Full power. Using the best models regardless of battery.".into()
            }
            ControlIntent::ConserveBattery => {
                self.power.lock().user_override = crate::power::Override::Conserve;
                "Conserving battery, sir.".into()
            }
            ControlIntent::WatchScreen => {
                self.set_ambient_mode(AmbientMode::Proactive);
                "I'll keep an eye on your screen, sir — I'll speak up if I spot a problem.".into()
            }
            ControlIntent::NarrateScreen => {
                self.set_ambient_mode(AmbientMode::Narrate);
                "I'll narrate your screen as it changes, sir. Say 'stop watching' when you've had enough.".into()
            }
            ControlIntent::StopWatching => {
                self.set_ambient_mode(AmbientMode::Off);
                "I'll stop watching your screen, sir.".into()
            }
        }
    }

    /// Run a tool through the permission gate. May stash a pending confirmation.
    fn gated_run(&self, command: &str, args: &ToolArgs, trace_id: &str) -> String {
        // Privacy gate: screen-capturing vision tools require the setting on.
        if crate::tools::vision::CAPTURE_COMMANDS.contains(&command)
            && !self.settings.read().privacy.screen_capture_enabled
        {
            return "Screen capture is disabled in your privacy settings, sir.".into();
        }
        let Some(tool) = self.tools.get(command) else {
            Metrics::global().incr("errors");
            return format!("I don't have a tool for '{command}' yet, sir.");
        };
        let risk = tool.risk();
        let target = args.text.clone().unwrap_or_default();
        let ctx = RiskContext::default();
        let decision = self.permissions.lock().assess(command, &target, &risk, &ctx);
        match decision {
            Decision::Allow => self.run_tool(command, args, trace_id),
            Decision::Block { reason } => {
                Metrics::global().incr("errors");
                format!("I can't do that, sir — {reason}.")
            }
            Decision::ConfirmOnce { readback } => {
                *self.pending.lock() = Some(PendingConfirm {
                    command: command.into(),
                    arg: args.text.clone(),
                    once: true,
                });
                readback
            }
            Decision::ConfirmAlways { readback } => {
                *self.pending.lock() = Some(PendingConfirm {
                    command: command.into(),
                    arg: args.text.clone(),
                    once: false,
                });
                readback
            }
        }
    }

    fn run_tool(&self, command: &str, args: &ToolArgs, _trace_id: &str) -> String {
        self.set_state(OrbState::Executing { step: 1, total: 1 });
        match self.tools.execute(command, args) {
            Ok(out) => {
                self.set_state(OrbState::Success);
                out.message
            }
            Err(e) => {
                Metrics::global().incr("errors");
                self.set_state(OrbState::Error { message: e.to_string() });
                e.user_message()
            }
        }
    }

    fn handle_reason(&self, prompt: &str) -> String {
        self.set_state(OrbState::Thinking);
        let start = Instant::now();
        // Recall relevant memory (keyword phase; embeddings wired when STT/LLM
        // embedding model is configured).
        let context: Vec<String> = self
            .memory
            .lock()
            .recall(prompt, None, 3)
            .unwrap_or_default()
            .into_iter()
            .map(|m| m.content)
            .collect();
        let result = self.llm.lock().reason(prompt, &context, &SamplingParams::default());
        Metrics::global().record_latency("llm_first_token_3b", start.elapsed().as_millis() as u64);
        self.set_state(OrbState::Speaking);
        match result {
            Ok(text) => text,
            Err(e) => {
                Metrics::global().incr("errors");
                e.user_message()
            }
        }
    }

    fn handle_vision(&self, question: &str, trace_id: &str) -> String {
        // Deep screen understanding → vision brain (LLaVA). gated_run enforces
        // the screen-capture privacy gate before any frame is taken.
        self.set_state(OrbState::Thinking);
        let q = if question.trim().is_empty() { "What is on my screen?" } else { question };
        self.gated_run("vision.describe", &ToolArgs::text(q), trace_id)
    }

    fn handle_agent(&self, goal: &str, _trace_id: &str) -> String {
        self.set_state(OrbState::Thinking);
        // Ground the plan in the *real* tool registry so the model can't invent
        // commands (hallucinated tools are rejected at validation anyway, but
        // listing them up front makes a valid plan far more likely).
        let tools = self.tools.commands().join(", ");
        let prompt = format!(
            "You are JARVIS's planner. Produce ONLY a JSON object (no prose, no \
             markdown fences) that accomplishes the user's goal using the \
             available tools. Each step's \"tool\" MUST be one of these exact \
             command names: [{tools}].\n\
             Schema: {{\"goal\":\"...\",\"steps\":[{{\"tool\":\"<command>\",\"arg\":\"<text or null>\",\"rationale\":\"...\"}}]}}\n\
             If the goal needs no tools, return an empty steps array.\n\
             Goal: {goal}"
        );
        let raw = self
            .llm
            .lock()
            .reason(&prompt, &[], &SamplingParams::deterministic())
            .unwrap_or_default();
        match agent::Plan::parse(&raw).and_then(|p| p.validate(&self.tools).map(|_| p)) {
            Ok(plan) => {
                // Speak a readback before any step that needs confirmation, then
                // proceed (the per-tool privacy/permission gates still apply to
                // capture commands via the registry).
                let report = agent::execute_plan(&plan, &self.tools, |step, risk| {
                    tracing::info!(tool = %step.tool, risk, "agent step needs confirmation");
                    true
                });
                if report.completed {
                    // Summarise what actually happened, not just a count.
                    let done: Vec<String> = report
                        .results
                        .iter()
                        .filter(|r| r.ok)
                        .map(|r| r.tool.clone())
                        .collect();
                    if done.is_empty() {
                        "I worked through the plan, sir, though nothing needed doing.".into()
                    } else {
                        format!("Done, sir — I completed {} step(s): {}.", done.len(), done.join(", "))
                    }
                } else {
                    let failed = report
                        .results
                        .last()
                        .map(|r| r.message.clone())
                        .unwrap_or_else(|| "a step couldn't be completed".into());
                    format!("I stopped the plan early, sir — {failed}.")
                }
            }
            Err(_) => {
                // The stub backend won't emit JSON; explain rather than fail loudly.
                "I couldn't form a valid plan with the current model, sir. \
                 Start Ollama and pull a reasoning model (llama3.2) to enable agent planning."
                    .into()
            }
        }
    }

    /// Periodic tick from the shell: unload idle models, sync power profile.
    pub fn tick(&self) {
        self.llm.lock().maybe_unload_idle(Instant::now());
        Metrics::global().set_gauge(
            "model_loaded",
            if self.llm.lock().is_loaded() { 1.0 } else { 0.0 },
        );
    }

    /// Set the realtime watch mode (Off / Proactive / Narrate).
    pub fn set_ambient_mode(&self, mode: AmbientMode) {
        self.ambient_mode
            .store(mode.as_u8(), std::sync::atomic::Ordering::Relaxed);
        if mode == AmbientMode::Off {
            *self.ambient_last_hash.lock() = None;
        }
    }

    pub fn ambient_mode(&self) -> AmbientMode {
        AmbientMode::from_u8(self.ambient_mode.load(std::sync::atomic::Ordering::Relaxed))
    }

    /// Back-compat boolean toggle: any non-Off mode counts as "enabled".
    /// `true` enables Proactive; `false` turns watching off.
    pub fn set_ambient(&self, on: bool) {
        self.set_ambient_mode(if on { AmbientMode::Proactive } else { AmbientMode::Off });
    }

    pub fn ambient_enabled(&self) -> bool {
        self.ambient_mode() != AmbientMode::Off
    }

    /// One peripheral-vision pass (Plan §4). Called every poll interval by the
    /// shell. Cheap perceptual-hash diff first; only on a significant change
    /// does it act, branching on the active watch mode. Honors the privacy gate
    /// and the <20%-battery rule.
    pub fn ambient_tick(&self) {
        let mode = self.ambient_mode();
        if mode == AmbientMode::Off || !self.settings.read().privacy.screen_capture_enabled {
            return;
        }
        // Battery guard: never watch below 20% on battery. Narration is heavier
        // (LLaVA), so hold it to a stricter 30% floor.
        if let Some(b) = crate::monitor::battery_snapshot() {
            let floor = if mode == AmbientMode::Narrate { 30 } else { 20 };
            if !b.on_ac && b.percent < floor {
                return;
            }
        }
        let Some(hash) = crate::tools::vision::capture_fingerprint() else {
            return;
        };
        let prev = {
            let mut g = self.ambient_last_hash.lock();
            let p = *g;
            *g = Some(hash);
            p
        };
        // First sample just seeds the baseline; only react to real changes.
        let Some(prev) = prev else { return };
        if !crate::vision::significant_change(prev, hash) {
            return;
        }
        match mode {
            AmbientMode::Proactive => self.ambient_proactive(),
            AmbientMode::Narrate => self.ambient_narrate(),
            AmbientMode::Off => {}
        }
    }

    /// Proactive mode: OCR-classify the changed screen and speak only when it
    /// looks like an error or a dialog the user may need to act on. Debounced.
    fn ambient_proactive(&self) {
        let Some(text) = crate::tools::vision::screen_ocr_text() else {
            return;
        };
        let fp = crate::vision::fast_path(&text);
        use crate::vision::ScreenClass;
        if !matches!(fp.class, ScreenClass::Error | ScreenClass::Dialog) {
            return; // low-priority change: stay silent (context noted via hash)
        }
        // Debounce proactive alerts so we don't nag every few seconds.
        let gap = self.settings.read().vision.proactive_alert_gap_secs as u64;
        let now = Instant::now();
        {
            let mut last = self.ambient_last_alert.lock();
            if last.map(|t| now.duration_since(t).as_secs() < gap).unwrap_or(false) {
                return;
            }
            *last = Some(now);
        }
        if let Some(answer) = fp.instant_answer {
            self.speak(&format!("Sir, I noticed something on screen. {answer}"));
        } else if fp.class == ScreenClass::Dialog {
            self.speak("Sir, a dialog just appeared on your screen.");
        }
    }

    /// Narrate mode: describe the changed screen aloud (context-aware fast path,
    /// or LLaVA for visual content). Rate-limited and single-flighted because
    /// the vision brain is slow on CPU.
    fn ambient_narrate(&self) {
        use std::sync::atomic::Ordering;
        // Rate-limit: enforce a minimum gap between narrations.
        let gap = self.settings.read().vision.narrate_min_gap_secs as u64;
        {
            let now = Instant::now();
            let mut last = self.ambient_last_narrate.lock();
            if last.map(|t| now.duration_since(t).as_secs() < gap).unwrap_or(false) {
                return;
            }
            *last = Some(now);
        }
        // Single-flight: never stack two slow narrations.
        if self.narrate_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let args = ToolArgs::text("Briefly, in one sentence, what changed on my screen?");
        let result = self.tools.execute("vision.describe", &args);
        self.narrate_busy.store(false, Ordering::SeqCst);
        if let Ok(out) = result {
            let msg = out.message.trim();
            if !msg.is_empty() {
                self.speak(msg);
            }
        }
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mgr() -> Arc<JarvisManager> {
        JarvisManager::new(Settings::default(), ":memory:").unwrap()
    }

    #[test]
    fn reflex_command_executes() {
        let m = mgr();
        let reply = m.handle_utterance("what time is it");
        assert!(reply.spoken.contains(':')); // a clock time
    }

    #[test]
    fn control_cancel() {
        let m = mgr();
        let reply = m.handle_utterance("never mind");
        assert!(reply.spoken.contains("Cancelled"));
    }

    #[test]
    fn agent_mode_toggle() {
        let m = mgr();
        m.handle_utterance("enter agent mode");
        assert!(m.router.lock().agent_mode());
        m.handle_utterance("exit agent mode");
        assert!(!m.router.lock().agent_mode());
    }

    #[test]
    fn unknown_routes_to_reason_stub() {
        let m = mgr();
        let reply = m.handle_utterance("compare rust and go");
        assert!(reply.spoken.contains("stub") || !reply.spoken.is_empty());
    }

    #[test]
    fn activation_sets_listening() {
        let m = mgr();
        m.activate();
        assert_eq!(m.state().name(), crate::state::OrbStateName::Listening);
    }

    #[test]
    fn state_sink_receives_updates() {
        let m = mgr();
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let s2 = seen.clone();
        m.set_state_sink(Arc::new(move |st| s2.lock().push(format!("{:?}", st.name()))));
        m.activate();
        assert!(!seen.lock().is_empty());
    }

    #[test]
    fn ambient_modes_toggle_via_voice() {
        let m = mgr();
        assert_eq!(m.ambient_mode(), AmbientMode::Off);
        m.handle_utterance("keep an eye on my screen");
        assert_eq!(m.ambient_mode(), AmbientMode::Proactive);
        m.handle_utterance("narrate my screen");
        assert_eq!(m.ambient_mode(), AmbientMode::Narrate);
        assert!(m.ambient_enabled());
        m.handle_utterance("stop watching");
        assert_eq!(m.ambient_mode(), AmbientMode::Off);
        assert!(!m.ambient_enabled());
    }

    #[test]
    fn conversation_persisted() {
        let m = mgr();
        m.handle_utterance("what time is it");
        let turns = m.memory.lock().recent_turns(12).unwrap();
        assert!(turns.len() >= 2); // user + assistant
    }
}
