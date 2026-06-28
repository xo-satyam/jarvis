use crate::observability::http_client;

pub struct WikiResult {
    pub title: String,
    pub extract: String,
    pub url: String,
}

pub fn search(topic: &str) -> Option<WikiResult> {
    let client = http_client();
    let url = "https://en.wikipedia.org/api/rest_v1/page/summary/";
    let encoded: String = topic
        .chars()
        .map(|c| if c == ' ' { '_' } else { c })
        .collect();

    let resp = client
        .get(&format!("{url}{encoded}"))
        .header("User-Agent", "JARVIS/0.1.0")
        .send()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: serde_json::Value = resp.json().ok()?;
    let title = json.get("title").and_then(|v| v.as_str())?.to_string();
    let extract = json.get("extract").and_then(|v| v.as_str())?.to_string();
    let page_url = json.get("content_urls").and_then(|u| u.get("desktop"))
        .and_then(|d| d.get("page")).and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://en.wikipedia.org/wiki/{encoded}"));
    Some(WikiResult { title, extract, url: page_url })
}
