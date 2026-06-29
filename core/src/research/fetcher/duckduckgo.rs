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
    parse(&json, query)
}

/// Pure parse of a DuckDuckGo Instant-Answer JSON body into a result, kept
/// separate from the network call so the field-extraction logic is testable
/// against malformed/empty payloads without hitting the API.
fn parse(json: &serde_json::Value, query: &str) -> Option<DdgResult> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_body_yields_no_result() {
        // A DDG response with no Answer/AbstractText (the common "no instant
        // answer" case) must not panic and must return None.
        let json = serde_json::json!({});
        assert!(parse(&json, "obscure query").is_none());
    }

    #[test]
    fn blank_fields_are_treated_as_missing() {
        let json = serde_json::json!({ "AbstractText": "", "Answer": "" });
        assert!(parse(&json, "q").is_none());
    }

    #[test]
    fn answer_preferred_over_abstract_and_falls_back_to_query_title() {
        let json = serde_json::json!({
            "Answer": "42",
            "AbstractText": "ignored when Answer present",
            "Source": "Wolfram",
        });
        let r = parse(&json, "meaning of life").expect("has content");
        assert_eq!(r.content, "42");
        assert_eq!(r.title, "meaning of life"); // no Heading → query
        assert_eq!(r.url.as_deref(), Some("Wolfram"));
    }

    #[test]
    fn heading_and_abstract_url_used_when_present() {
        let json = serde_json::json!({
            "AbstractText": "Rust is a systems language.",
            "Heading": "Rust",
            "AbstractURL": "https://example.com/rust",
        });
        let r = parse(&json, "rust").expect("has content");
        assert_eq!(r.title, "Rust");
        assert_eq!(r.content, "Rust is a systems language.");
        assert_eq!(r.url.as_deref(), Some("https://example.com/rust"));
    }
}
