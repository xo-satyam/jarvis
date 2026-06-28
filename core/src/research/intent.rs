use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResearchTrigger {
    SelectedText,
    Screen,
    Voice,
}

impl ResearchTrigger {
    pub fn as_str(&self) -> &'static str {
        match self {
            ResearchTrigger::SelectedText => "selected_text",
            ResearchTrigger::Screen => "screen",
            ResearchTrigger::Voice => "voice",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResearchDepth {
    Quick,
    Standard,
    Deep,
}

impl ResearchDepth {
    pub fn query_count(&self) -> usize {
        match self {
            ResearchDepth::Quick => 3,
            ResearchDepth::Standard => 5,
            ResearchDepth::Deep => 8,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            ResearchDepth::Quick => "quick",
            ResearchDepth::Standard => "standard",
            ResearchDepth::Deep => "deep",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceRef {
    pub title: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResearchResult {
    pub id: String,
    pub topic: String,
    pub trigger: ResearchTrigger,
    pub source_text: Option<String>,
    pub summary: String,
    pub key_facts: Vec<String>,
    pub deep_context: String,
    pub practical_examples: Vec<String>,
    pub related_topics: Vec<String>,
    pub sources: Vec<SourceRef>,
    pub confidence: f32,
    pub depth: ResearchDepth,
    pub duration_ms: u64,
}

impl ResearchResult {
    pub fn spoken_summary(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("Researching {}. ", self.topic));
        out.push_str(&self.summary);
        if !self.key_facts.is_empty() {
            out.push_str(" Key facts: ");
            let top: Vec<&str> = self.key_facts.iter().take(3).map(|s| s.as_str()).collect();
            out.push_str(&top.join(". "));
            out.push('.');
        }
        out.push_str(" I've saved the full research, sir.");
        out
    }

    pub fn short_id(&self) -> &str {
        &self.id[..8]
    }
}
