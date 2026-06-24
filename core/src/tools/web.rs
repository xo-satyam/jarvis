//! Web tools (Plan §4.1 WEB capability).
//!
//! HTTP via a single shared reqwest client (observability::http_client) — the
//! plan's "one Client, always" rule to avoid port exhaustion. Web content is
//! UNTRUSTED: callers must route results through the trust boundary
//! (read-only, no chaining). Uses DuckDuckGo's instant-answer API (no key).

use super::{Tool, ToolArgs, ToolOutput};
use crate::error::{JarvisError, Result};
use crate::safety::ToolRisk;

/// Weather via wttr.in (no API key, free, on-demand). Location defaults to the
/// caller's IP-detected city when no argument is given. Output is untrusted web
/// content but the query itself is a trusted direct request (read-only).
pub struct WeatherTool;

impl Tool for WeatherTool {
    fn command(&self) -> &'static str {
        "web.weather"
    }
    fn risk(&self) -> ToolRisk {
        ToolRisk { base: 0.1, destructive: false }
    }
    fn execute(&self, a: &ToolArgs) -> Result<ToolOutput> {
        let location = a.text.as_deref().unwrap_or("").trim();
        let url = format!("https://wttr.in/{}?format=j1", urlencode(location));
        let client = crate::observability::http_client();
        let resp = client
            .get(&url)
            .header("User-Agent", "JARVIS/0.1.0")
            .send()
            .map_err(|e| JarvisError::NetworkTimeout(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(JarvisError::NetworkTimeout(format!("weather service HTTP {}", resp.status())));
        }
        let json: serde_json::Value = resp
            .json()
            .map_err(|e| JarvisError::Other(format!("bad weather response: {e}")))?;
        Ok(ToolOutput::ok(summarize(&json, location)))
    }
}

fn summarize(json: &serde_json::Value, requested: &str) -> String {
    let cur = &json["current_condition"][0];
    let temp = cur["temp_C"].as_str().unwrap_or("?");
    let feels = cur["FeelsLikeC"].as_str().unwrap_or(temp);
    let desc = cur["weatherDesc"][0]["value"].as_str().unwrap_or("unknown");
    let humidity = cur["humidity"].as_str().unwrap_or("?");
    let wind = cur["windspeedKmph"].as_str().unwrap_or("?");
    let area = json["nearest_area"][0]["areaName"][0]["value"]
        .as_str()
        .map(|s| s.to_string())
        .unwrap_or_else(|| if requested.is_empty() { "your area".into() } else { requested.to_string() });
    format!(
        "In {area} it's {temp}°C ({desc}), feels like {feels}°C, humidity {humidity}%, wind {wind} km/h, sir."
    )
}

/// Minimal URL path encoding for a location component.
fn urlencode(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            ' ' => "+".to_string(),
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' | '.' | ',' => c.to_string(),
            _ => format!("%{:02X}", c as u32 & 0xFF),
        })
        .collect()
}

pub struct WebSearchTool;

impl Tool for WebSearchTool {
    fn command(&self) -> &'static str {
        "web.search"
    }
    fn risk(&self) -> ToolRisk {
        // Read-only; low risk, but output is untrusted content.
        ToolRisk { base: 0.2, destructive: false }
    }
    fn execute(&self, a: &ToolArgs) -> Result<ToolOutput> {
        let query = a
            .text
            .as_deref()
            .ok_or_else(|| JarvisError::InvalidInput("search for what, sir?".into()))?;
        let client = crate::observability::http_client();
        let url = "https://api.duckduckgo.com/";
        let resp = client
            .get(url)
            .header("User-Agent", "JARVIS/0.1.0")
            .query(&[("q", query), ("format", "json"), ("no_html", "1")])
            .send()
            .map_err(|e| JarvisError::NetworkTimeout(e.to_string()))?;
        let json: serde_json::Value = resp
            .json()
            .map_err(|e| JarvisError::Other(format!("bad search response: {e}")))?;
        let abstract_text = json
            .get("AbstractText")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        let answer = json.get("Answer").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
        let summary = answer
            .or(abstract_text)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("I searched for '{query}' but found no instant answer, sir."));
        Ok(ToolOutput::ok(summary))
    }
}
