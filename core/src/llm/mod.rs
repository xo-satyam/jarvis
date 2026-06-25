//! LLM engine — Layer 2 reasoning (Plan §3.2, §15).
//!
//! Two tiers (FAST 3B / REASONING 8B), only one loaded at a time. Lazy load,
//! warm KV cache, auto-unload on idle. The actual inference runtime is behind
//! the [`LlmBackend`] trait so llama.cpp (via FFI, feature `llama`) or a local
//! HTTP runtime can drop in without touching callers. A deterministic stub
//! backend keeps the whole pipeline runnable and unit-testable offline.

pub mod download;
pub mod ollama;

pub use ollama::OllamaBackend;

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

use crate::error::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelTier {
    /// Llama 3.2 3B Q4_K_M — ~2GB, ~800ms TTFT.
    Fast,
    /// Mistral 7B / Llama 3.1 8B Q4_K_M — ~5GB, ~1500ms TTFT.
    Reasoning,
}

impl ModelTier {
    pub fn from_str(s: &str) -> ModelTier {
        match s {
            "8b" | "reasoning" => ModelTier::Reasoning,
            _ => ModelTier::Fast,
        }
    }
    pub fn gguf_name(&self) -> &'static str {
        match self {
            ModelTier::Fast => "Llama-3.2-3B-Instruct-Q4_K_M.gguf",
            ModelTier::Reasoning => "Meta-Llama-3.1-8B-Instruct-Q4_K_M.gguf",
        }
    }
}

/// Sampling parameters (plan: temp=0.7 reasoning, temp=0.0 JSON plans).
#[derive(Debug, Clone)]
pub struct SamplingParams {
    pub temperature: f32,
    pub top_p: f32,
    pub repeat_penalty: f32,
    pub max_tokens: u32,
}

impl Default for SamplingParams {
    fn default() -> Self {
        SamplingParams { temperature: 0.7, top_p: 0.9, repeat_penalty: 1.1, max_tokens: 512 }
    }
}

impl SamplingParams {
    /// Deterministic params for JSON plan generation (agent mode).
    pub fn deterministic() -> Self {
        SamplingParams { temperature: 0.0, top_p: 1.0, repeat_penalty: 1.0, max_tokens: 1024 }
    }
}

/// A chat message for the prompt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String, // "system" | "user" | "assistant"
    pub content: String,
}

/// The inference runtime. Implementors own a single model context behind their
/// own mutex (llama.cpp C API is NOT thread-safe — one context, one thread).
pub trait LlmBackend: Send + Sync {
    fn name(&self) -> &str;
    fn load(&mut self, tier: ModelTier) -> Result<()>;
    fn unload(&mut self);
    fn is_loaded(&self) -> bool;
    /// Run inference and return the full completion. Streaming variants would
    /// push tokens to a channel; kept synchronous here for testability.
    fn complete(&mut self, messages: &[ChatMessage], params: &SamplingParams) -> Result<String>;
}

/// Deterministic offline backend: echoes a structured acknowledgement. Lets the
/// pipeline run end-to-end and tests assert routing without a GPU or model.
pub struct StubBackend {
    loaded: Option<ModelTier>,
}

impl Default for StubBackend {
    fn default() -> Self {
        StubBackend { loaded: None }
    }
}

impl LlmBackend for StubBackend {
    fn name(&self) -> &str {
        "stub"
    }
    fn load(&mut self, tier: ModelTier) -> Result<()> {
        self.loaded = Some(tier);
        Ok(())
    }
    fn unload(&mut self) {
        self.loaded = None;
    }
    fn is_loaded(&self) -> bool {
        self.loaded.is_some()
    }
    fn complete(&mut self, messages: &[ChatMessage], _p: &SamplingParams) -> Result<String> {
        let last = messages
            .iter()
            .rev()
            .find(|m| m.role == "user")
            .map(|m| m.content.to_lowercase())
            .unwrap_or_default();
        // Offline smalltalk so JARVIS still feels responsive without a model.
        let reply = if last.contains("who are you") || last.contains("your name") || last.contains("about you") || last.contains("about yourself") {
            "I'm JARVIS, your private on-device assistant, sir. I run entirely on this Mac — no cloud."
        } else if last.contains("what can you do") || last.contains("help") || last.contains("commands") {
            "I can tell you the time, date, weather, and battery, report system load, open apps, \
             adjust volume, and search the web — all by voice, sir."
        } else if last.contains("hello") || last.contains("hi ") || last.contains("hey") || last == "hi" {
            "Good day, sir. How may I help?"
        } else if last.contains("thank") {
            "My pleasure, sir."
        } else {
            "For full conversation I'd need a local model running, sir — start Ollama and pull \
             llama3.2. Meanwhile I can tell the time, weather, battery, open apps, and more."
        };
        Ok(reply.to_string())
    }
}

/// Manages model lifecycle around a backend: lazy load, idle auto-unload,
/// warm KV cache (the system prompt is replayed on load).
pub struct LlmEngine {
    backend: Box<dyn LlmBackend>,
    tier: ModelTier,
    last_used: Option<Instant>,
    idle_timeout: Duration,
    keep_loaded: bool,
    system_prompt: String,
}

impl LlmEngine {
    pub fn new(backend: Box<dyn LlmBackend>, tier: ModelTier, idle_minutes: u32, keep_loaded: bool) -> Self {
        LlmEngine {
            backend,
            tier,
            last_used: None,
            idle_timeout: Duration::from_secs(idle_minutes as u64 * 60),
            keep_loaded,
            system_prompt: default_system_prompt(),
        }
    }

    pub fn set_tier(&mut self, tier: ModelTier) {
        if tier != self.tier {
            self.backend.unload();
            self.tier = tier;
        }
    }

    pub fn set_system_prompt(&mut self, prompt: impl Into<String>) {
        self.system_prompt = prompt.into();
    }

    /// Generate a response to a user prompt with optional recalled context.
    pub fn reason(&mut self, user: &str, context: &[String], params: &SamplingParams) -> Result<String> {
        self.ensure_loaded()?;
        let mut messages = vec![ChatMessage { role: "system".into(), content: self.system_prompt.clone() }];
        if !context.is_empty() {
            messages.push(ChatMessage {
                role: "system".into(),
                content: format!("Relevant memory:\n{}", context.join("\n")),
            });
        }
        messages.push(ChatMessage { role: "user".into(), content: user.into() });
        let out = self.backend.complete(&messages, params)?;
        self.last_used = Some(Instant::now());
        Ok(out)
    }

    fn ensure_loaded(&mut self) -> Result<()> {
        if !self.backend.is_loaded() {
            tracing::info!(?self.tier, "loading model (lazy)");
            self.backend.load(self.tier)?;
        }
        Ok(())
    }

    /// Called periodically by the manager. Unloads if idle past the timeout and
    /// keep_loaded is off (Plan §3.2 model lifecycle).
    pub fn maybe_unload_idle(&mut self, now: Instant) {
        if self.keep_loaded || !self.backend.is_loaded() {
            return;
        }
        if let Some(last) = self.last_used {
            if now.duration_since(last) >= self.idle_timeout {
                tracing::info!("unloading idle model");
                self.backend.unload();
                self.last_used = None;
            }
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.backend.is_loaded()
    }
}

fn default_system_prompt() -> String {
    "You are JARVIS, a calm, refined British AI assistant running entirely on \
     the user's device. Be concise, accurate, and helpful. You never invent \
     facts; if unsure you offer to find out. You address the user as 'sir'."
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier_parsing() {
        assert_eq!(ModelTier::from_str("8b"), ModelTier::Reasoning);
        assert_eq!(ModelTier::from_str("3b"), ModelTier::Fast);
        assert_eq!(ModelTier::from_str("garbage"), ModelTier::Fast);
    }

    #[test]
    fn lazy_load_on_first_reason() {
        let mut e = LlmEngine::new(Box::new(StubBackend::default()), ModelTier::Fast, 10, false);
        assert!(!e.is_loaded());
        let out = e.reason("hello", &[], &SamplingParams::default()).unwrap();
        assert!(e.is_loaded());
        assert!(!out.is_empty());
    }

    #[test]
    fn idle_unload() {
        let mut e = LlmEngine::new(Box::new(StubBackend::default()), ModelTier::Fast, 0, false);
        e.reason("hi", &[], &SamplingParams::default()).unwrap();
        assert!(e.is_loaded());
        e.maybe_unload_idle(Instant::now());
        assert!(!e.is_loaded()); // 0-minute timeout → unloads immediately
    }

    #[test]
    fn keep_loaded_prevents_unload() {
        let mut e = LlmEngine::new(Box::new(StubBackend::default()), ModelTier::Fast, 0, true);
        e.reason("hi", &[], &SamplingParams::default()).unwrap();
        e.maybe_unload_idle(Instant::now());
        assert!(e.is_loaded());
    }

    #[test]
    fn deterministic_params_for_plans() {
        assert_eq!(SamplingParams::deterministic().temperature, 0.0);
    }
}
