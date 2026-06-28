use std::path::PathBuf;

use crate::error::Result;

use super::intent::ResearchResult;

pub fn ensure_schema(conn: &rusqlite::Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS research_sessions (
            id          TEXT PRIMARY KEY,
            topic       TEXT NOT NULL,
            trigger     TEXT NOT NULL,
            source_text TEXT,
            summary     TEXT NOT NULL,
            key_facts   TEXT NOT NULL,
            deep_context TEXT NOT NULL,
            practical_examples TEXT NOT NULL DEFAULT '[]',
            related_topics TEXT NOT NULL,
            sources     TEXT NOT NULL,
            confidence  REAL NOT NULL,
            depth       TEXT NOT NULL,
            duration_ms INTEGER NOT NULL,
            created_at  TEXT NOT NULL DEFAULT (datetime('now'))
        );

        CREATE INDEX IF NOT EXISTS idx_research_topic ON research_sessions(topic);
        CREATE INDEX IF NOT EXISTS idx_research_created ON research_sessions(created_at);"
    )?;
    // Try to create FTS table (may fail if FTS5 not available, but that's OK)
    let _ = conn.execute_batch(
        "CREATE VIRTUAL TABLE IF NOT EXISTS research_fts USING fts5(
            topic, summary, key_facts, deep_context,
            content='research_sessions', content_rowid='rowid'
        );"
    );
    Ok(())
}

pub fn save_result(conn: &rusqlite::Connection, result: &ResearchResult) -> Result<()> {
    ensure_schema(conn)?;

    conn.execute(
        "INSERT OR REPLACE INTO research_sessions
            (id, topic, trigger, source_text, summary, key_facts, deep_context,
             practical_examples, related_topics, sources, confidence, depth, duration_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        rusqlite::params![
            result.id,
            result.topic,
            result.trigger.as_str(),
            result.source_text,
            result.summary,
            serde_json::to_string(&result.key_facts).unwrap_or_default(),
            result.deep_context,
            serde_json::to_string(&result.practical_examples).unwrap_or_default(),
            serde_json::to_string(&result.related_topics).unwrap_or_default(),
            serde_json::to_string(&result.sources).unwrap_or_default(),
            result.confidence,
            result.depth.as_str(),
            result.duration_ms,
        ],
    )?;

    // Update FTS index (best-effort)
    let _ = conn.execute(
        "INSERT INTO research_fts(rowid, topic, summary, key_facts, deep_context)
         VALUES (last_insert_rowid(), ?1, ?2, ?3, ?4)",
        rusqlite::params![
            result.topic,
            result.summary,
            serde_json::to_string(&result.key_facts).unwrap_or_default(),
            result.deep_context,
        ],
    );

    Ok(())
}

pub fn data_dir() -> PathBuf {
    let base = crate::platform::data_dir();
    base.join("research")
}

pub fn db_path() -> PathBuf {
    data_dir().join("research.db")
}
