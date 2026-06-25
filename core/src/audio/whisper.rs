//! whisper.cpp STT backend (feature `whisper`).
//!
//! Loads a ggml whisper model and transcribes 16kHz mono f32 PCM — the exact
//! format cpal capture produces. English models (`*.en`) are faster/more
//! accurate for English (plan's whisper.cpp gotchas). The model context is
//! held behind the engine and reused across utterances (kept warm).

use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use super::SttBackend;
use crate::error::{JarvisError, Result};

pub struct WhisperStt {
    ctx: WhisperContext,
}

impl WhisperStt {
    /// Load a ggml model from disk (e.g. `ggml-tiny.en.bin`).
    pub fn load(model_path: &str) -> Result<Self> {
        let ctx = WhisperContext::new_with_params(model_path, WhisperContextParameters::default())
            .map_err(|e| JarvisError::SttExhausted(format!("whisper load failed: {e}")))?;
        Ok(WhisperStt { ctx })
    }
}

impl SttBackend for WhisperStt {
    fn name(&self) -> &str {
        "whisper.cpp"
    }

    fn transcribe(&mut self, pcm: &[f32]) -> Result<String> {
        if pcm.is_empty() {
            return Ok(String::new());
        }
        let mut state = self
            .ctx
            .create_state()
            .map_err(|e| JarvisError::SttExhausted(format!("whisper state: {e}")))?;

        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_language(Some("en"));
        params.set_translate(false);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        // Use available cores but leave headroom for the UI.
        let threads = (std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) as i32 - 1).max(1);
        params.set_n_threads(threads);

        state
            .full(params, pcm)
            .map_err(|e| JarvisError::SttExhausted(format!("whisper inference: {e}")))?;

        let n = state
            .full_n_segments()
            .map_err(|e| JarvisError::SttExhausted(e.to_string()))?;
        let mut out = String::new();
        for i in 0..n {
            if let Ok(seg) = state.full_get_segment_text(i) {
                out.push_str(&seg);
            }
        }
        Ok(out.trim().to_string())
    }
}
