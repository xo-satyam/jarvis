use crate::observability::http_client;

pub fn research_gap_fill(topic: &str, depth: usize) -> Option<String> {
    let prompt = format!(
        "You are a research assistant. Provide a concise, factual paragraph about: {topic}. \
         Include key concepts, how it works, and why it matters. Max {depth} sentences. \
         If you don't know the answer, say 'I don't have information on this topic.'"
    );
    let body = serde_json::json!({
        "model": "llama3.2:3b",
        "prompt": prompt,
        "stream": false,
        "options": {
            "temperature": 0.3,
            "max_tokens": 512
        }
    });
    let client = http_client();
    let resp = client
        .post("http://localhost:11434/api/generate")
        .json(&body)
        .send()
        .ok()?;
    let json: serde_json::Value = resp.json().ok()?;
    json.get("response").and_then(|v| v.as_str()).map(|s| s.trim().to_string())
}
