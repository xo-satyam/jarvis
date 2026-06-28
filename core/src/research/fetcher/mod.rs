pub mod duckduckgo;
pub mod local_llm;
pub mod wikipedia;

use std::sync::mpsc;
use std::thread;
use std::time::Instant;

use super::intent::{ResearchDepth, SourceRef};

pub struct FetchedSource {
    pub title: String,
    pub content: String,
    pub url: Option<String>,
    pub source_name: &'static str,
}

pub fn fetch_all(topic: &str, queries: &[String], depth: ResearchDepth) -> Vec<FetchedSource> {
    let start = Instant::now();
    let max_dur = match depth {
        ResearchDepth::Quick => std::time::Duration::from_secs(6),
        ResearchDepth::Standard => std::time::Duration::from_secs(12),
        ResearchDepth::Deep => std::time::Duration::from_secs(25),
    };
    let topic_owned = topic.to_string();

    let (tx, rx) = mpsc::channel();

    // DuckDuckGo searches
    for q in queries.iter().take(depth.query_count()) {
        let tx = tx.clone();
        let q = q.clone();
        thread::spawn(move || {
            if let Some(r) = duckduckgo::search(&q) {
                let _ = tx.send(FetchedSource {
                    title: r.title,
                    content: r.content,
                    url: r.url,
                    source_name: "DuckDuckGo",
                });
            }
        });
    }

    // Wikipedia
    let tx_w = tx.clone();
    thread::spawn(move || {
        if let Some(r) = wikipedia::search(&topic_owned) {
            let _ = tx_w.send(FetchedSource {
                title: r.title,
                content: r.extract,
                url: Some(r.url),
                source_name: "Wikipedia",
            });
        }
    });

    drop(tx); // close sender so rx can terminate

    let mut results: Vec<FetchedSource> = Vec::new();
    while let Ok(src) = rx.recv_timeout(max_dur) {
        results.push(src);
        if start.elapsed() >= max_dur {
            break;
        }
    }

    results.sort_by(|a, b| {
        let a_score = if a.source_name == "Wikipedia" { 2 } else { 1 };
        let b_score = if b.source_name == "Wikipedia" { 2 } else { 1 };
        b_score.cmp(&a_score)
    });
    results.truncate(8);
    results
}

pub fn to_source_refs(sources: &[FetchedSource]) -> Vec<SourceRef> {
    sources
        .iter()
        .map(|s| SourceRef {
            title: format!("{} — {}", s.source_name, s.title),
            url: s.url.clone(),
        })
        .collect()
}
