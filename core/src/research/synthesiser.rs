use std::time::Instant;

use crate::error::Result;
use crate::observability::http_client;

use super::fetcher::{FetchedSource, to_source_refs};
use super::intent::{ResearchDepth, ResearchResult, ResearchTrigger};

pub fn synthesize(
    topic: &str,
    trigger: ResearchTrigger,
    source_text: Option<String>,
    sources: &[FetchedSource],
    depth: ResearchDepth,
    conversation_history: &[String],
) -> Result<ResearchResult> {
    let start = Instant::now();
    let sources_json = build_sources_json(sources);
    let max_tokens = match depth {
        ResearchDepth::Quick => 512,
        ResearchDepth::Standard => 1024,
        ResearchDepth::Deep => 2048,
    };

    let context_block = if conversation_history.is_empty() {
        String::new()
    } else {
        format!("\nRecent conversation context:\n{}\n", conversation_history.join("\n"))
    };

    let prompt = format!(
        "You are a research assistant synthesising information from multiple sources.

Topic: {topic}{context_block}
Sources collected:
{sources_json}

Produce a structured research result in this exact JSON format (no markdown, no code fences, just raw JSON):
{{
  \"summary\": \"2–4 sentence plain English explanation of what this is and why it matters\",
  \"key_facts\": [\"fact 1\", \"fact 2\", \"fact 3\"],
  \"deep_context\": \"Background, how it works, why it exists. 3–5 sentences.\",
  \"practical_examples\": [\"example 1\", \"example 2\"],
  \"related_topics\": [\"topic 1\", \"topic 2\", \"topic 3\"],
  \"confidence\": 0.0–1.0
}}

Rules:
- No hallucination. If the sources don't say it, don't include it.
- Cite which source each fact comes from in parentheses.
- Prefer concrete facts over vague generalities.
- Use plain English."
    );

    let body = serde_json::json!({
        "model": "llama3.2:3b",
        "prompt": prompt,
        "stream": false,
        "options": {
            "temperature": 0.3,
            "max_tokens": max_tokens
        }
    });

    let client = http_client();
    let resp = client
        .post("http://localhost:11434/api/generate")
        .json(&body)
        .send()
        .map_err(|e| crate::error::JarvisError::Other(format!("synthesis LLM call failed: {e}")))?;

    let json: serde_json::Value = resp
        .json()
        .map_err(|e| crate::error::JarvisError::Other(format!("synthesis JSON parse failed: {e}")))?;

    let text = json
        .get("response")
        .and_then(|v| v.as_str())
        .ok_or_else(|| crate::error::JarvisError::Other("no response from synthesis LLM".into()))?;

    let parsed: serde_json::Value = serde_json::from_str(text)
        .or_else(|_| {
            // Try to extract JSON from markdown code fences
            let cleaned = text
                .trim_start_matches("```json")
                .trim_start_matches("```")
                .trim_end_matches("```")
                .trim();
            serde_json::from_str(cleaned)
        })
        .map_err(|e| crate::error::JarvisError::Other(format!(
            "synthesis LLM returned invalid JSON: {e}\nRaw: {text}"
        )))?;

    let summary = parsed.get("summary").and_then(|v| v.as_str()).unwrap_or("No summary available.").to_string();
    let key_facts: Vec<String> = parsed
        .get("key_facts")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    let deep_context = parsed.get("deep_context").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let practical_examples: Vec<String> = parsed
        .get("practical_examples")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    let related_topics: Vec<String> = parsed
        .get("related_topics")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    let confidence = parsed.get("confidence").and_then(|v| v.as_f64()).unwrap_or(0.5) as f32;

    let result = ResearchResult {
        id: uuid::Uuid::new_v4().to_string(),
        topic: topic.to_string(),
        trigger,
        source_text,
        summary,
        key_facts,
        deep_context,
        practical_examples,
        related_topics,
        sources: to_source_refs(sources),
        confidence,
        depth,
        duration_ms: start.elapsed().as_millis() as u64,
    };

    Ok(result)
}

fn build_sources_json(sources: &[FetchedSource]) -> String {
    sources
        .iter()
        .enumerate()
        .map(|(i, s)| format!("[{}] {}: {}", i + 1, s.title, s.content))
        .collect::<Vec<_>>()
        .join("\n")
}
