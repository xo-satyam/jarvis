//! whisper.cpp STT backend (feature `whisper`).
//!
//! Loads a ggml whisper model and transcribes 16kHz mono f32 PCM — the exact
//! format cpal capture produces. English models (`*.en`) are faster/more
//! accurate for English (plan's whisper.cpp gotchas). The model context is
//! held behind the engine and reused across utterances (kept warm).

use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use super::SttBackend;
use crate::error::{JarvisError, Result};

/// Map user-friendly language codes to whisper model language codes
fn whisper_lang_code(lang: &str) -> &'static str {
    match lang.to_lowercase().as_str() {
        "auto" => "",
        "en" | "english" => "en",
        "hi" | "hindi" | "hindustani" => "hi",
        "ta" | "tamil" => "ta",
        "te" | "telugu" => "te",
        "bn" | "bengali" | "bangla" => "bn",
        "mr" | "marathi" => "mr",
        "gu" | "gujarati" => "gu",
        "pa" | "punjabi" => "pa",
        "ml" | "malayalam" => "ml",
        "kn" | "kannada" => "kn",
        "fr" | "french" => "fr",
        "de" | "german" => "de",
        "es" | "spanish" => "es",
        "it" | "italian" => "it",
        "ja" | "japanese" => "ja",
        "ko" | "korean" => "ko",
        "zh" | "chinese" => "zh",
        "ru" | "russian" => "ru",
        _ => "", // Let whisper auto-detect
    }
}

pub struct WhisperStt {
    ctx: WhisperContext,
    /// Whisper language code, or None to auto-detect (multilingual models only).
    lang: Option<String>,
}

impl WhisperStt {
    /// Load a ggml model from disk (e.g. `ggml-tiny.en.bin`). Defaults to
    /// English decoding (the `.en` models are English-only).
    pub fn load(model_path: &str) -> Result<Self> {
        Self::load_with_lang(model_path, "en")
    }

    /// Load a model and pin the decode language. `lang` accepts friendly names
    /// ("hindi", "tamil") or codes ("hi", "ta"); "auto"/"" auto-detects (only
    /// meaningful for the multilingual, non-`.en`, models).
    pub fn load_with_lang(model_path: &str, lang: &str) -> Result<Self> {
        let ctx = WhisperContext::new_with_params(model_path, WhisperContextParameters::default())
            .map_err(|e| JarvisError::SttExhausted(format!("whisper load failed: {e}")))?;
        let code = whisper_lang_code(lang);
        let lang = (!code.is_empty()).then(|| code.to_string());
        Ok(WhisperStt { ctx, lang })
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
        // whisper.cpp needs at least 1s (16k samples) — pad with silence if shorter.
        let padded = if pcm.len() < 16_000 {
            let mut buf = Vec::with_capacity(16_000);
            buf.extend_from_slice(pcm);
            buf.resize(16_000, 0.0);
            buf
        } else {
            pcm.to_vec()
        };
        let mut state = self
            .ctx
            .create_state()
            .map_err(|e| JarvisError::SttExhausted(format!("whisper state: {e}")))?;

        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        // Pin the configured language (None → whisper auto-detects). English
        // `.en` models ignore anything but English regardless.
        params.set_language(self.lang.as_deref());
        params.set_translate(false);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        // Use available cores but leave headroom for the UI.
        let threads = (std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) as i32 - 1).max(1);
        params.set_n_threads(threads);

        state
            .full(params, &padded)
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
