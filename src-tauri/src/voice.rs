//! Voice interaction loop — the Iron-Man-style hands-free experience.
//!
//! On activation: orb → Listening, capture the mic until trailing silence
//! (VAD), transcribe with whisper, route through the manager (which speaks the
//! reply), and — for permission-gated actions — listen again for a spoken
//! yes/no. The whole flow is gated behind the `voice` feature; without it,
//! activation still wakes the orb and JARVIS explains how to enable voice.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use jarvis_core::JarvisManager;
use tauri::AppHandle;
// `Emitter::emit` is only called from the voice-gated listen loop.
#[cfg(feature = "voice")]
use tauri::Emitter;

pub struct VoiceEngine {
    manager: Arc<JarvisManager>,
    // Used by the voice-gated listen loop to emit mic level / heard text.
    #[cfg_attr(not(feature = "voice"), allow(dead_code))]
    app: AppHandle,
    busy: AtomicBool,
    restart: AtomicBool,
    // parking_lot::Mutex never poisons, so a panic while transcribing can't
    // cascade into every later lock — `.lock()` returns the guard directly.
    #[cfg(feature = "voice")]
    stt: parking_lot::Mutex<Option<jarvis_core::audio::whisper::WhisperStt>>,
}

impl VoiceEngine {
    pub fn new(manager: Arc<JarvisManager>, app: AppHandle) -> Arc<Self> {
        Arc::new(VoiceEngine {
            manager,
            app,
            busy: AtomicBool::new(false),
            restart: AtomicBool::new(false),
            #[cfg(feature = "voice")]
            stt: parking_lot::Mutex::new(None),
        })
    }

    /// Activation entry point (triple-⌘, hotkey, or tray). Starts one listen→
    /// respond cycle if not already mid-session (a repeat press is barge-in).
    pub fn trigger(self: &Arc<Self>) {
        if self.busy.swap(true, Ordering::SeqCst) {
            // Already listening/speaking → treat as barge-in.
            self.manager.stop_speaking();
            return;
        }
        self.manager.activate();
        let me = self.clone();
        std::thread::spawn(move || {
            me.run_once();
            me.busy.store(false, Ordering::SeqCst);
        });
    }

    /// Interrupt the current session and restart listening immediately.
    /// Called from the Option-key listener.
    pub fn interrupt_and_listen(self: &Arc<Self>) {
        self.restart.store(true, Ordering::SeqCst);
        self.manager.stop_speaking();
        // Spin until the old run_once() exits (listen_once checks the flag).
        while self.busy.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        self.busy.store(true, Ordering::SeqCst);
        self.restart.store(false, Ordering::SeqCst);
        self.manager.activate();
        let me = self.clone();
        std::thread::spawn(move || {
            me.run_once();
            me.busy.store(false, Ordering::SeqCst);
        });
    }

    #[cfg(feature = "voice")]
    fn run_once(&self) {
        use jarvis_core::state::OrbState;
        if let Err(e) = self.ensure_stt() {
            self.manager.speak(&format!(
                "I couldn't ready the speech model, sir: {e}"
            ));
            self.manager.set_state(OrbState::Awake);
            return;
        }
        let text = match self.listen_once() {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!("capture failed: {e}");
                self.manager.speak(
                    "I couldn't access the microphone, sir. Please grant microphone permission.",
                );
                self.manager.set_state(OrbState::Awake);
                return;
            }
        };
        if text.trim().is_empty() {
            self.manager.set_state(OrbState::Awake);
            return;
        }
        tracing::info!("heard: {text}");
        let _ = self.app.emit("jarvis-heard", &text);

        let reply = self.manager.handle_utterance(&text);

        // Permission-gated actions return a readback ending in a question —
        // listen for a spoken confirmation.
        if needs_confirmation(&reply.spoken) {
            self.manager.set_state(OrbState::Listening { level: 0.0 });
            if let Ok(answer) = self.listen_once() {
                let affirmative = is_affirmative(&answer);
                self.manager.handle_confirmation(affirmative);
            } else {
                self.manager.handle_confirmation(false);
            }
        }
    }

    #[cfg(not(feature = "voice"))]
    fn run_once(&self) {
        self.manager.speak(
            "Voice input is not compiled in, sir. Rebuild with the voice feature, \
             or type to me in the settings panel.",
        );
        self.manager.set_state(jarvis_core::state::OrbState::Awake);
    }

    /// Download (first run) + load the whisper model lazily.
    #[cfg(feature = "voice")]
    fn ensure_stt(&self) -> Result<(), String> {
        use jarvis_core::audio::{whisper::WhisperStt, whisper_model_spec};
        use jarvis_core::llm::download::download_and_verify;

        if self.stt.lock().is_some() {
            return Ok(());
        }
        let (model, lang) = {
            let s = self.manager.settings.read();
            (s.voice.stt_model.clone(), s.voice.stt_language.clone())
        };
        // English (or "auto") uses the smaller, faster `.en` model; any other
        // language needs the multilingual model (no `.en` suffix).
        let multilingual = !matches!(lang.to_lowercase().as_str(), "" | "auto" | "en" | "english");
        let spec_name = if multilingual { model.clone() } else { format!("{model}.en") };
        let spec = whisper_model_spec(&spec_name);
        // First run: the model isn't on disk yet — tell the user we're fetching
        // it so the wait isn't silent.
        if !jarvis_core::llm::download::verify(&spec).unwrap_or(false) {
            self.manager
                .speak("One moment, sir — downloading the speech model. This happens only once.");
        }
        let app = self.app.clone();
        let path = download_and_verify(&spec, move |done, total| {
            let pct = if total > 0 { (done * 100 / total) as u32 } else { 0 };
            let _ = app.emit("model-download", pct);
        })
        .map_err(|e| e.to_string())?;
        let lang = if multilingual { lang.as_str() } else { "en" };
        let stt = WhisperStt::load_with_lang(path.to_str().ok_or("bad model path")?, lang)
            .map_err(|e| e.to_string())?;
        *self.stt.lock() = Some(stt);
        Ok(())
    }

    /// Capture one utterance: stream mic frames → VAD end-of-speech → trim →
    /// whisper transcribe. Emits live mic level to the orb for the waveform.
    #[cfg(feature = "voice")]
    fn listen_once(&self) -> Result<String, String> {
        use jarvis_core::audio::capture::CaptureSession;
        use jarvis_core::audio::vad::{rms, Vad};
        use jarvis_core::audio::SttBackend;
        use jarvis_core::state::OrbState;
        use std::time::{Duration, Instant};

        self.manager.set_state(OrbState::Listening { level: 0.0 });
        let session = CaptureSession::start().map_err(|e| e.to_string())?;

        let mut vad = Vad::default_stt();
        let mut buf: Vec<f32> = Vec::with_capacity(16_000 * 8);
        let mut any_speech = false;
        let started = Instant::now();

        loop {
            // Check for interrupt/restart signal (Option key press).
            if self.restart.load(Ordering::SeqCst) {
                return Ok(String::new());
            }
            match session.frames.recv_timeout(Duration::from_millis(250)) {
                Ok(frame) => {
                    let level = rms(&frame);
                    let _ = self.app.emit("mic-level", (level * 6.0).min(1.0));
                    if vad.is_speech(&frame) {
                        any_speech = true;
                    }
                    buf.extend_from_slice(&frame);
                    if vad.push(&frame) {
                        break; // trailing silence → end of speech
                    }
                }
                Err(_) => { /* no frame yet */ }
            }
            // Safety limits: 15s max utterance; 6s with no speech → give up.
            if started.elapsed() > Duration::from_secs(15) {
                break;
            }
            if !any_speech && started.elapsed() > Duration::from_secs(6) {
                return Ok(String::new());
            }
        }
        let _ = self.app.emit("mic-level", 0.0);
        self.manager.set_state(OrbState::Thinking);

        let pcm = Vad::trim_silence(&buf, 0.01, 1024).to_vec();
        // Require real speech of meaningful length before invoking whisper.
        // Without this, a brief cough/click (any_speech flips true, then silence
        // ends the loop) yields a sub-half-second clip that whisper "transcribes"
        // into a phantom phrase like "Thank you." Drop it instead.
        const MIN_SPEECH_SAMPLES: usize = 6_400; // 0.4s at 16kHz
        if !any_speech || pcm.len() < MIN_SPEECH_SAMPLES {
            return Ok(String::new());
        }
        let mut guard = self.stt.lock();
        let stt = guard.as_mut().ok_or("stt not loaded")?;
        // The whisper context is kept warm across utterances; each call creates
        // a fresh decode state internally, so there's no accuracy drift to
        // reload for. (Previously the model was needlessly reloaded from disk
        // every 3 transcriptions — pure waste.)
        stt.transcribe(&pcm).map_err(|e| e.to_string())
    }
}

/// Does a reply ask for confirmation (permission readback)?
#[allow(dead_code)]
fn needs_confirmation(reply: &str) -> bool {
    let r = reply.to_lowercase();
    r.contains("is that right") || r.contains("shall i") || r.contains("confirm")
}

/// Interpret a spoken yes/no.
#[allow(dead_code)]
fn is_affirmative(answer: &str) -> bool {
    let a = answer.to_lowercase();
    ["yes", "yeah", "yep", "do it", "confirm", "go ahead", "please do", "sure", "correct"]
        .iter()
        .any(|w| a.contains(w))
}
