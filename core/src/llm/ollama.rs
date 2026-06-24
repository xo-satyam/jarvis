//! Ollama backend — a local, $0, no-key LLM runtime (llama.cpp under the hood).
//!
//! This is the pragmatic default local backend: if the user runs `ollama`
//! (default `http://127.0.0.1:11434`) JARVIS reasons for real. When Ollama is
//! unreachable, `complete` returns a clear degraded message instead of a hard
//! error, so the assistant stays usable. A native in-process llama.cpp binding
//! can replace this behind the same [`LlmBackend`] trait (feature `llama`).

use serde_json::json;

use super::{ChatMessage, LlmBackend, ModelTier, SamplingParams};
use crate::error::Result;

pub struct OllamaBackend {
    host: String,
    model: String,
    loaded: bool,
}

impl OllamaBackend {
    pub fn new() -> Self {
        let host = std::env::var("OLLAMA_HOST")
            .unwrap_or_else(|_| "http://127.0.0.1:11434".into());
        OllamaBackend { host, model: model_for(ModelTier::Fast).into(), loaded: false }
    }

    /// True if an Ollama server answers on the configured host.
    pub fn is_available(&self) -> bool {
        crate::observability::http_client()
            .get(format!("{}/api/tags", self.host))
            .send()
            .map(|r| r.status().is_success())
            .unwrap_or(false)
    }
}

/// Map a tier to a sensible default Ollama model tag.
fn model_for(tier: ModelTier) -> &'static str {
    match tier {
        ModelTier::Fast => "llama3.2:3b",
        ModelTier::Reasoning => "llama3.1:8b",
    }
}

impl Default for OllamaBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl LlmBackend for OllamaBackend {
    fn name(&self) -> &str {
        "ollama"
    }
    fn load(&mut self, tier: ModelTier) -> Result<()> {
        self.model = model_for(tier).into();
        self.loaded = true;
        Ok(())
    }
    fn unload(&mut self) {
        self.loaded = false;
    }
    fn is_loaded(&self) -> bool {
        self.loaded
    }
    fn complete(&mut self, messages: &[ChatMessage], params: &SamplingParams) -> Result<String> {
        let body = json!({
            "model": self.model,
            "messages": messages.iter().map(|m| json!({"role": m.role, "content": m.content})).collect::<Vec<_>>(),
            "stream": false,
            "options": {
                "temperature": params.temperature,
                "top_p": params.top_p,
                "repeat_penalty": params.repeat_penalty,
                "num_predict": params.max_tokens,
            }
        });
        let resp = crate::observability::http_client()
            .post(format!("{}/api/chat", self.host))
            .json(&body)
            .send();
        match resp {
            Ok(r) if r.status().is_success() => {
                let v: serde_json::Value = r.json().unwrap_or_default();
                Ok(v["message"]["content"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_string())
            }
            Ok(r) => Ok(format!(
                "My local model returned an error (HTTP {}), sir. Is the '{}' model pulled in Ollama?",
                r.status(),
                self.model
            )),
            Err(_) => Ok(format!(
                "I can reason offline once a local model is running, sir. \
                 Install Ollama and run `ollama pull {}` to enable it.",
                self.model
            )),
        }
    }
}
