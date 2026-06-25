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
use tauri::{AppHandle, Emitter};

pub struct VoiceEngine {
    manager: Arc<JarvisManager>,
    app: AppHandle,
    busy: AtomicBool,
    #[cfg(feature = "voice")]
    stt: std::sync::Mutex<Option<jarvis_core::audio::whisper::WhisperStt>>,
}

impl VoiceEngine {
    pub fn new(manager: Arc<JarvisManager>, app: AppHandle) -> Arc<Self> {
        Arc::new(VoiceEngine {
            manager,
            app,
            busy: AtomicBool::new(false),
            #[cfg(feature = "voice")]
            stt: std::sync::Mutex::new(None),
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

        if self.stt.lock().unwrap().is_some() {
            return Ok(());
        }
        let model = self.manager.settings.read().voice.stt_model.clone();
        let spec = whisper_model_spec(&format!("{model}.en"));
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
        let stt = WhisperStt::load(path.to_str().ok_or("bad model path")?)
            .map_err(|e| e.to_string())?;
        *self.stt.lock().unwrap() = Some(stt);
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

        let trimmed = Vad::trim_silence(&buf, 0.01, 1024).to_vec();
        if trimmed.is_empty() {
            return Ok(String::new());
        }
        let mut guard = self.stt.lock().unwrap();
        let stt = guard.as_mut().ok_or("stt not loaded")?;
        stt.transcribe(&trimmed).map_err(|e| e.to_string())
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
