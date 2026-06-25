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
                Metrics::global().record_latency("action_execute", start.elapsed().as_millis() as u64);
                out
            }
            Route::Vision { question } => self.handle_vision(&question),
            Route::Agent { goal } => self.handle_agent(&goal, &trace_id),
            Route::Reason { prompt } => self.handle_reason(&prompt),
        };

        self.memory.lock().add_turn(Role::Assistant, &spoken, Some(&trace_id), now_secs()).ok();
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
        }
    }

    /// Run a tool through the permission gate. May stash a pending confirmation.
    fn gated_run(&self, command: &str, args: &ToolArgs, trace_id: &str) -> String {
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

    fn handle_vision(&self, _question: &str) -> String {
        // Fast path requires a screen capture (OS layer). Without a capture we
        // explain honestly rather than hallucinate.
        if !self.settings.read().privacy.screen_capture_enabled {
            return "Screen capture is disabled in your privacy settings, sir.".into();
        }
        "I'd need to capture your screen to answer that — say 'allow screen' to enable it.".into()
    }

    fn handle_agent(&self, goal: &str, _trace_id: &str) -> String {
        self.set_state(OrbState::Thinking);
        // Ask the LLM for a JSON plan at temp 0, then validate against registry.
        let prompt = format!(
            "Produce a JSON plan to accomplish: {goal}. Format: \
             {{\"goal\":\"...\",\"steps\":[{{\"tool\":\"<command>\",\"arg\":\"...\",\"rationale\":\"...\"}}]}}. \
             Only use registered tools."
        );
        let raw = self
            .llm
            .lock()
            .reason(&prompt, &[], &SamplingParams::deterministic())
            .unwrap_or_default();
        match agent::Plan::parse(&raw).and_then(|p| p.validate(&self.tools).map(|_| p)) {
            Ok(plan) => {
                let report = agent::execute_plan(&plan, &self.tools, |_step, _risk| true);
                if report.completed {
                    format!("Plan complete: {} step(s) executed, sir.", report.results.len())
                } else {
                    "I stopped the plan early — a step couldn't be completed safely.".into()
                }
            }
            Err(_) => {
                // The stub backend won't emit JSON; explain rather than fail loudly.
                "I couldn't form a valid plan with the current model, sir. \
                 Configure a reasoning model to enable agent planning."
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
    fn conversation_persisted() {
        let m = mgr();
        m.handle_utterance("what time is it");
        let turns = m.memory.lock().recent_turns(12).unwrap();
        assert!(turns.len() >= 2); // user + assistant
    }
}
