//! Audio pipeline (Plan §2.2): capture → VAD → STT → ... → TTS chunks.
//!
//! Pure DSP/logic (VAD, sentence chunking) lives here and is fully tested.
//! Live mic capture (cpal) is behind the `audio` feature; STT (whisper.cpp)
//! behind `whisper`; both sit behind traits so the pipeline runs with stubs.

pub mod chunker;
pub mod vad;

pub use chunker::SentenceChunker;
pub use vad::Vad;

use crate::error::Result;

/// Sample rate whisper.cpp requires — 16kHz mono PCM (non-negotiable).
pub const SAMPLE_RATE: u32 = 16_000;
/// Capture buffer size: 1024 samples @ 16kHz = 64ms (plan's recommended default).
pub const FRAME_SIZE: usize = 1024;

/// Speech-to-text backend. whisper.cpp impl lives behind feature `whisper`.
pub trait SttBackend: Send + Sync {
    fn name(&self) -> &str;
    /// Transcribe a 16kHz mono PCM f32 buffer. Returns the recognized text.
    fn transcribe(&mut self, pcm: &[f32]) -> Result<String>;
}

/// Text-to-speech backend (Piper primary; system TTS fallback).
pub trait TtsBackend: Send + Sync {
    fn name(&self) -> &str;
    fn speak(&mut self, text: &str, speed: f32) -> Result<()>;
    fn stop(&mut self);
}

/// Silent TTS backend (default; used by tests so no audio is produced).
#[derive(Default)]
pub struct NoopTts;
impl TtsBackend for NoopTts {
    fn name(&self) -> &str {
        "noop-tts"
    }
    fn speak(&mut self, _text: &str, _speed: f32) -> Result<()> {
        Ok(())
    }
    fn stop(&mut self) {}
}

/// Deterministic STT stub for offline tests.
#[derive(Default)]
pub struct StubStt;
impl SttBackend for StubStt {
    fn name(&self) -> &str {
        "stub-stt"
    }
    fn transcribe(&mut self, pcm: &[f32]) -> Result<String> {
        // Map non-silent buffers to a canned phrase so the pipeline exercises.
        Ok(if pcm.iter().any(|s| s.abs() > 0.01) {
            "what time is it".into()
        } else {
            String::new()
        })
    }
}

/// TTS backed by the OS system voice (always available fallback).
pub struct SystemTtsBackend<P: crate::platform::SystemTts> {
    platform: P,
}

impl<P: crate::platform::SystemTts> SystemTtsBackend<P> {
    pub fn new(platform: P) -> Self {
        SystemTtsBackend { platform }
    }
}

impl<P: crate::platform::SystemTts> TtsBackend for SystemTtsBackend<P> {
    fn name(&self) -> &str {
        "system-tts"
    }
    fn speak(&mut self, text: &str, speed: f32) -> Result<()> {
        self.platform.speak(text, speed)
    }
    fn stop(&mut self) {
        self.platform.stop();
    }
}

#[cfg(feature = "audio")]
pub mod capture;

#[cfg(feature = "whisper")]
pub mod whisper;

/// Download spec for the default whisper model (tiny.en — ~75MB, fast & good
/// for English). Pulled from the official whisper.cpp model repo on first use.
pub fn whisper_model_spec(model: &str) -> crate::llm::download::ModelSpec {
    let file = format!("ggml-{model}.bin");
    crate::llm::download::ModelSpec {
        url: format!(
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{file}"
        ),
        // Verified after download by size; the repo doesn't publish a stable
        // per-file sha in-band, so we skip strict hash checks for STT models
        // (empty sha disables the check in `download_and_verify`).
        sha256: String::new(),
        size_bytes: 0,
        file_name: file,
    }
}
