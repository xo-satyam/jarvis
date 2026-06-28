use crate::observability::http_client;

pub struct DdgResult {
    pub title: String,
    pub content: String,
    pub url: Option<String>,
}

pub fn search(query: &str) -> Option<DdgResult> {
    let client = http_client();
    let url = "https://api.duckduckgo.com/";
    let resp = client
        .get(url)
        .query(&[("q", query), ("format", "json"), ("no_html", "1")])
        .send()
        .ok()?;
    let json: serde_json::Value = resp.json().ok()?;

    let abstract_text = json
        .get("AbstractText")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    let answer = json.get("Answer").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    let abstract_url = json.get("AbstractURL").and_then(|v| v.as_str());
    let source = json.get("Source").and_then(|v| v.as_str());
    let heading = json.get("Heading").and_then(|v| v.as_str());

    let content = answer.or(abstract_text)?.to_string();
    let title = heading.unwrap_or(query).to_string();
    let url = abstract_url.map(|s| s.to_string()).or_else(|| source.map(|s| s.to_string()));
    Some(DdgResult { title, content, url })
}
