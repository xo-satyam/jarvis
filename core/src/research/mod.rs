pub mod context;
pub mod fetcher;
pub mod intent;
pub mod output;
pub mod query_builder;
pub mod synthesiser;

use std::sync::Mutex;

use once_cell::sync::OnceCell;

use crate::error::Result;

use self::context::collect_context;
use self::fetcher::fetch_all;
use self::intent::{ResearchDepth, ResearchResult, ResearchTrigger};
use self::output::save_result;
use self::query_builder::build_queries;
use self::synthesiser::synthesize;

static DB: OnceCell<Mutex<rusqlite::Connection>> = OnceCell::new();

fn get_db() -> Result<&'static Mutex<rusqlite::Connection>> {
    DB.get_or_try_init(|| {
        std::fs::create_dir_all(output::data_dir())?;
        let conn = rusqlite::Connection::open(output::db_path())?;
        output::ensure_schema(&conn)?;
        Ok(Mutex::new(conn))
    })
}

pub fn run_research(
    topic: &str,
    trigger: ResearchTrigger,
    _source_text: Option<String>,
    depth: ResearchDepth,
) -> Result<ResearchResult> {
    let ctx = collect_context(topic, trigger);
    let effective_topic = ctx
        .selected_text
        .as_deref()
        .filter(|t| !t.is_empty() && t.len() < 200)
        .unwrap_or(topic);
    let ctx_selected = ctx.selected_text.clone();

    let queries = build_queries(effective_topic, depth);
    let sources = fetch_all(effective_topic, &queries, depth);

    let result = synthesize(
        effective_topic,
        ctx.trigger,
        ctx_selected,
        &sources,
        depth,
        &ctx.conversation_history,
    )?;

    if let Ok(db) = get_db() {
        if let Ok(conn) = db.lock() {
            let _ = save_result(&conn, &result);
        }
    }

    Ok(result)
}

pub fn search_history(query: &str) -> Result<Vec<ResearchResult>> {
    let db = get_db()?;
    let conn = db.lock().map_err(|_| {
        crate::error::JarvisError::Other("research database lock failed".into())
    })?;
    let sql = if query.trim().is_empty() {
        "SELECT id, topic, trigger, source_text, summary, key_facts, deep_context,
                practical_examples, related_topics, sources, confidence, depth, duration_ms
         FROM research_sessions ORDER BY created_at DESC LIMIT 10".to_string()
    } else {
        format!(
            "SELECT rs.id, rs.topic, rs.trigger, rs.source_text, rs.summary, rs.key_facts,
                    rs.deep_context, rs.practical_examples, rs.related_topics, rs.sources,
                    rs.confidence, rs.depth, rs.duration_ms
             FROM research_sessions rs
             JOIN research_fts fts ON rs.rowid = fts.rowid
             WHERE research_fts MATCH ?1
             ORDER BY rank LIMIT 10"
        )
    };

    let mut stmt = conn.prepare(&sql)?;
    let rows = if query.trim().is_empty() {
        stmt.query_map([], row_to_result)?
    } else {
        stmt.query_map([query], row_to_result)?
    };

    let mut results = Vec::new();
    for row in rows {
        results.push(row?);
    }
    Ok(results)
}

fn row_to_result(row: &rusqlite::Row) -> rusqlite::Result<ResearchResult> {
    let trigger_str: String = row.get(2)?;
    let depth_str: String = row.get(10)?;
    Ok(ResearchResult {
        id: row.get(0)?,
        topic: row.get(1)?,
        trigger: match trigger_str.as_str() {
            "selected_text" => ResearchTrigger::SelectedText,
            "screen" => ResearchTrigger::Screen,
            _ => ResearchTrigger::Voice,
        },
        source_text: row.get(3)?,
        summary: row.get(4)?,
        key_facts: serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or_default(),
        deep_context: row.get(6)?,
        practical_examples: serde_json::from_str(&row.get::<_, String>(7)?).unwrap_or_default(),
        related_topics: serde_json::from_str(&row.get::<_, String>(8)?).unwrap_or_default(),
        sources: serde_json::from_str(&row.get::<_, String>(9)?).unwrap_or_default(),
        confidence: row.get(11)?,
        depth: match depth_str.as_str() {
            "quick" => ResearchDepth::Quick,
            "deep" => ResearchDepth::Deep,
            _ => ResearchDepth::Standard,
        },
        duration_ms: row.get(12)?,
    })
}
