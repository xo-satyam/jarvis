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

/// Read the current selection from clipboard. macOS only: uses Cmd+C via
/// Accessibility then pbpaste. Waits 250ms for the clipboard to settle.
#[cfg(target_os = "macos")]
fn selected_text() -> Option<String> {
    use std::process::Command;
    crate::tools::vision::osascript(
        r#"tell application "System Events" to keystroke "c" using command down"#,
    );
    std::thread::sleep(std::time::Duration::from_millis(250));
    let out = Command::new("pbpaste").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

/// Whether a query argument is just a selection reference ("this", "that", "it")
/// rather than a concrete search topic.
#[cfg(target_os = "macos")]
fn is_selection_ref(s: &str) -> bool {
    let s = s.trim();
    if matches!(s, "this" | "that" | "it") {
        return true;
    }
    let phrases = [
        "on web", "on the web", "in browser", "in my browser",
        "it on web", "it on the web", "this on web", "that on web",
        "this on the web", "that on the web",
        "on it", "on this", "on that",
        "about it", "about this", "about that",
    ];
    phrases.contains(&s)
}

/// Resolve the search query: prefer the passed arg unless it's a selection
/// reference, in which case fall back to reading the clipboard selection.
#[cfg(target_os = "macos")]
fn resolve_search_query(a: &ToolArgs) -> String {
    if let Some(arg) = a.text.as_deref() {
        let trimmed = arg.trim();
        if !trimmed.is_empty() && !is_selection_ref(trimmed) {
            return trimmed.to_string();
        }
    }
    selected_text().unwrap_or_default()
}

/// Perform a DuckDuckGo instant-answer search (synchronous, blocking HTTP).
#[cfg(target_os = "macos")]
fn duck_search_sync(query: &str) -> String {
    let client = crate::observability::http_client();
    let url = "https://api.duckduckgo.com/";
    let resp = match client
        .get(url)
        .header("User-Agent", "JARVIS/0.1.0")
        .query(&[("q", query), ("format", "json"), ("no_html", "1")])
        .send()
    {
        Ok(r) => r,
        Err(_) => return format!("I searched for '{query}' but couldn't reach the web, sir."),
    };
    let json: serde_json::Value = match resp.json() {
        Ok(j) => j,
        Err(_) => return format!("I searched for '{query}' but got a strange response, sir."),
    };
    let abstract_text = json
        .get("AbstractText")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    let answer = json.get("Answer").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    answer
        .or(abstract_text)
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("I searched for '{query}' but found no instant answer, sir."))
}

/// Search the selected text — reads the selection (or uses the provided query)
/// and returns spoken results via DuckDuckGo. Also opens Google in the browser.
pub struct WebSearchSelectedTool;

impl Tool for WebSearchSelectedTool {
    fn command(&self) -> &'static str {
        "web.search_selected"
    }
    fn risk(&self) -> ToolRisk {
        ToolRisk { base: 0.2, destructive: false }
    }
    fn execute(&self, a: &ToolArgs) -> Result<ToolOutput> {
        #[cfg(target_os = "macos")]
        {
            let query = resolve_search_query(a);
            if query.is_empty() {
                return Ok(ToolOutput::ok("I don't see any text selected, sir."));
            }
            let encoded = urlencode_query(&query);
            let url = format!("https://www.google.com/search?q={encoded}");
            let _ = crate::platform::current_open_url(&url);
            let result = duck_search_sync(&query);
            Ok(ToolOutput::ok(result))
        }
        #[cfg(not(target_os = "macos"))]
        Ok(ToolOutput::unverified("Search selected isn't wired on this OS yet, sir."))
    }
}

/// Query string percent-encoding (spaces → %20, encode special chars).
fn urlencode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}
