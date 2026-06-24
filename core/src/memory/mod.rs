//! Memory store (Plan §8, Spec C).
//!
//! SQLite (rusqlite) with WAL mode + busy timeout + FTS5 full-text search +
//! the custom vector index for semantic recall. Holds episodic/semantic/
//! procedural memory plus the conversation ring buffer. Two-phase retrieval:
//! FTS5 keyword then vector semantic, merged & ranked.
//!
//! Production gotchas honored: WAL mode mandatory, busy_timeout=5000, porter
//! stemming on the FTS table, parameterized queries only.

pub mod vector;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::error::Result;
use vector::VectorIndex;

pub const SCHEMA_VERSION: u32 = 1;

/// Memory category (Plan §8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryKind {
    Episodic,
    Semantic,
    Procedural,
}

impl MemoryKind {
    fn as_str(&self) -> &'static str {
        match self {
            MemoryKind::Episodic => "episodic",
            MemoryKind::Semantic => "semantic",
            MemoryKind::Procedural => "procedural",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Memory {
    pub id: i64,
    pub kind: MemoryKind,
    pub content: String,
    pub created_at: i64,
    pub important: bool,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    System,
}

impl Role {
    fn as_str(&self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::System => "system",
        }
    }
    fn parse(s: &str) -> Role {
        match s {
            "assistant" => Role::Assistant,
            "system" => Role::System,
            _ => Role::User,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Turn {
    pub id: i64,
    pub timestamp: i64,
    pub role: Role,
    pub content: String,
    pub trace_id: Option<String>,
    pub pinned: bool,
}

pub struct MemoryStore {
    conn: Connection,
    index: VectorIndex,
}

impl MemoryStore {
    /// Open (or create) the store at `path`. Pass ":memory:" for tests.
    pub fn open(path: &str) -> Result<Self> {
        let conn = Connection::open(path)?;
        Self::pragmas(&conn)?;
        let mut store = MemoryStore { conn, index: VectorIndex::new() };
        store.migrate()?;
        store.load_vectors()?;
        Ok(store)
    }

    fn pragmas(conn: &Connection) -> Result<()> {
        // WAL mode mandatory (concurrent reads while writing).
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // Busy timeout 5s (default 0 fails immediately under contention).
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        Ok(())
    }

    fn migrate(&mut self) -> Result<()> {
        let v: u32 = self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap_or(0);
        if v >= SCHEMA_VERSION {
            return Ok(());
        }
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS memories (
                id          INTEGER PRIMARY KEY,
                kind        TEXT NOT NULL,
                content     TEXT NOT NULL,
                created_at  INTEGER NOT NULL,
                important   INTEGER NOT NULL DEFAULT 0,
                embedding   BLOB
            );

            -- FTS5 with porter stemming + unicode tokenizer (so "running"
            -- matches "run"). External-content table mirrors `memories`.
            CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
                content,
                content='memories',
                content_rowid='id',
                tokenize='porter unicode61'
            );

            CREATE TRIGGER IF NOT EXISTS memories_ai AFTER INSERT ON memories BEGIN
                INSERT INTO memories_fts(rowid, content) VALUES (new.id, new.content);
            END;
            CREATE TRIGGER IF NOT EXISTS memories_ad AFTER DELETE ON memories BEGIN
                INSERT INTO memories_fts(memories_fts, rowid, content) VALUES('delete', old.id, old.content);
            END;
            CREATE TRIGGER IF NOT EXISTS memories_au AFTER UPDATE ON memories BEGIN
                INSERT INTO memories_fts(memories_fts, rowid, content) VALUES('delete', old.id, old.content);
                INSERT INTO memories_fts(rowid, content) VALUES (new.id, new.content);
            END;

            -- Conversation ring buffer (Spec C).
            CREATE TABLE IF NOT EXISTS conversations (
                id          INTEGER PRIMARY KEY,
                timestamp   INTEGER NOT NULL,
                role        TEXT NOT NULL,
                content     TEXT NOT NULL,
                trace_id    TEXT,
                pinned      INTEGER NOT NULL DEFAULT 0
            );
            "#,
        )?;
        self.conn
            .pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(())
    }

    fn load_vectors(&mut self) -> Result<()> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, embedding FROM memories WHERE embedding IS NOT NULL")?;
        let rows = stmt.query_map([], |r| {
            let id: i64 = r.get(0)?;
            let blob: Vec<u8> = r.get(1)?;
            Ok((id, blob))
        })?;
        for row in rows {
            let (id, blob) = row?;
            self.index.upsert(id, decode_vec(&blob));
        }
        Ok(())
    }

    // ---- memories ----

    /// Store a memory. `embedding` optional (semantic search needs it).
    /// `now` injected for deterministic tests.
    pub fn remember(
        &mut self,
        kind: MemoryKind,
        content: &str,
        important: bool,
        embedding: Option<Vec<f32>>,
        now: i64,
    ) -> Result<i64> {
        let blob = embedding.as_ref().map(|v| encode_vec(v));
        self.conn.execute(
            "INSERT INTO memories (kind, content, created_at, important, embedding) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![kind.as_str(), content, now, important as i32, blob],
        )?;
        let id = self.conn.last_insert_rowid();
        if let Some(v) = embedding {
            self.index.upsert(id, v);
        }
        Ok(id)
    }

    /// Keyword search via FTS5 (Plan §8.2 phase 1, <5ms for 10K).
    pub fn search_text(&self, query: &str, limit: usize) -> Result<Vec<Memory>> {
        let mut stmt = self.conn.prepare(
            "SELECT m.id, m.kind, m.content, m.created_at, m.important, bm25(memories_fts) AS rank
             FROM memories_fts JOIN memories m ON m.id = memories_fts.rowid
             WHERE memories_fts MATCH ?1 ORDER BY rank LIMIT ?2",
        )?;
        let rows = stmt.query_map(rusqlite::params![query, limit as i64], Self::row_to_memory)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Two-phase retrieval (Plan §8.2): FTS5 keyword + vector semantic, merged
    /// and ranked. Falls back to FTS5-only when no `query_embedding` provided.
    pub fn recall(
        &self,
        query: &str,
        query_embedding: Option<&[f32]>,
        limit: usize,
    ) -> Result<Vec<Memory>> {
        let mut merged: std::collections::HashMap<i64, Memory> = Default::default();

        // Phase 1 — keyword.
        for (rank, m) in self.search_text(query, limit * 2)?.into_iter().enumerate() {
            let mut m = m;
            m.score = 1.0 / (1.0 + rank as f32); // reciprocal-rank style
            merged.insert(m.id, m);
        }

        // Phase 2 — semantic (if embedding available).
        if let Some(qe) = query_embedding {
            for (id, sim) in self.index.search(qe, limit * 2) {
                if let Some(m) = self.get(id)? {
                    let entry = merged.entry(id).or_insert(Memory { score: 0.0, ..m });
                    entry.score += sim; // fuse keyword + semantic
                }
            }
        }

        let mut out: Vec<Memory> = merged.into_values().collect();
        out.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
        out.truncate(limit);
        Ok(out)
    }

    pub fn get(&self, id: i64) -> Result<Option<Memory>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, kind, content, created_at, important, 0.0 FROM memories WHERE id = ?1",
        )?;
        let mut rows = stmt.query_map([id], Self::row_to_memory)?;
        Ok(rows.next().transpose()?)
    }

    /// Forget by topic (FTS match) or everything. Returns rows removed.
    pub fn forget(&mut self, topic: Option<&str>) -> Result<usize> {
        let n = match topic {
            None => self.conn.execute("DELETE FROM memories WHERE important = 0", [])?,
            Some(t) => {
                let ids: Vec<i64> = {
                    let mut stmt = self
                        .conn
                        .prepare("SELECT rowid FROM memories_fts WHERE memories_fts MATCH ?1")?;
                    let rows = stmt.query_map([t], |r| r.get::<_, i64>(0))?;
                    rows.collect::<std::result::Result<_, _>>()?
                };
                for id in &ids {
                    self.index.remove(*id);
                }
                let mut count = 0;
                for id in ids {
                    count += self
                        .conn
                        .execute("DELETE FROM memories WHERE id = ?1 AND important = 0", [id])?;
                }
                count
            }
        };
        Ok(n)
    }

    fn row_to_memory(r: &rusqlite::Row) -> rusqlite::Result<Memory> {
        let kind_s: String = r.get(1)?;
        Ok(Memory {
            id: r.get(0)?,
            kind: match kind_s.as_str() {
                "semantic" => MemoryKind::Semantic,
                "procedural" => MemoryKind::Procedural,
                _ => MemoryKind::Episodic,
            },
            content: r.get(2)?,
            created_at: r.get(3)?,
            important: r.get::<_, i32>(4)? != 0,
            score: r.get::<_, f64>(5).unwrap_or(0.0) as f32,
        })
    }

    // ---- conversation ring buffer (Spec C) ----

    pub fn add_turn(&self, role: Role, content: &str, trace_id: Option<&str>, now: i64) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO conversations (timestamp, role, content, trace_id, pinned) VALUES (?1,?2,?3,?4,0)",
            rusqlite::params![now, role.as_str(), content, trace_id],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Mark a new session boundary (Spec C).
    pub fn mark_session(&self, now: i64) -> Result<()> {
        self.add_turn(Role::System, "— New Session —", None, now)?;
        Ok(())
    }

    /// Last `n` turns (ring buffer; default 12 per Spec C).
    pub fn recent_turns(&self, n: usize) -> Result<Vec<Turn>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, timestamp, role, content, trace_id, pinned FROM conversations
             ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([n as i64], |r| {
            Ok(Turn {
                id: r.get(0)?,
                timestamp: r.get(1)?,
                role: Role::parse(&r.get::<_, String>(2)?),
                content: r.get(3)?,
                trace_id: r.get(4)?,
                pinned: r.get::<_, i32>(5)? != 0,
            })
        })?;
        let mut v: Vec<Turn> = rows.collect::<std::result::Result<_, _>>()?;
        v.reverse(); // chronological
        Ok(v)
    }

    /// Pin the most recent user/assistant turns ("remember this").
    pub fn pin_recent(&self, n: usize) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE conversations SET pinned = 1 WHERE id IN
             (SELECT id FROM conversations ORDER BY id DESC LIMIT ?1)",
            [n as i64],
        )?)
    }

    /// Auto-clean: unpinned turns older than `cutoff` are removed (Spec C
    /// compresses to a summary; here we delete after the summary is stored).
    pub fn clean_old_turns(&self, cutoff: i64) -> Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM conversations WHERE pinned = 0 AND timestamp < ?1 AND content != '— New Session —'",
            [cutoff],
        )?)
    }
}

/// Encode an f32 vector to little-endian bytes for BLOB storage.
fn encode_vec(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for f in v {
        out.extend_from_slice(&f.to_le_bytes());
    }
    out
}

fn decode_vec(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> MemoryStore {
        MemoryStore::open(":memory:").unwrap()
    }

    #[test]
    fn remember_and_text_search() {
        let mut s = store();
        s.remember(MemoryKind::Semantic, "Mom's birthday is March 15", false, None, 1000).unwrap();
        s.remember(MemoryKind::Episodic, "Discussed running the marathon", false, None, 1001).unwrap();
        let hits = s.search_text("birthday", 5).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].content.contains("birthday"));
    }

    #[test]
    fn porter_stemming_matches_inflections() {
        let mut s = store();
        s.remember(MemoryKind::Episodic, "I was running processes", false, None, 1).unwrap();
        // "run process" should match "running processes" via porter stemmer
        let hits = s.search_text("run", 5).unwrap();
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn semantic_recall_fuses_scores() {
        let mut s = store();
        s.remember(MemoryKind::Semantic, "cat facts", false, Some(vec![1.0, 0.0]), 1).unwrap();
        s.remember(MemoryKind::Semantic, "dog facts", false, Some(vec![0.0, 1.0]), 2).unwrap();
        let res = s.recall("facts", Some(&[1.0, 0.0]), 2).unwrap();
        assert_eq!(res[0].content, "cat facts"); // semantic boost ranks cat first
    }

    #[test]
    fn conversation_ring_buffer() {
        let s = store();
        s.mark_session(100).unwrap();
        s.add_turn(Role::User, "hello", None, 101).unwrap();
        s.add_turn(Role::Assistant, "Good evening, sir.", None, 102).unwrap();
        let turns = s.recent_turns(12).unwrap();
        assert_eq!(turns.len(), 3);
        assert_eq!(turns[0].content, "— New Session —");
        assert_eq!(turns[2].role, Role::Assistant);
    }

    #[test]
    fn pin_protects_from_clean() {
        let s = store();
        s.add_turn(Role::User, "keep me", None, 10).unwrap();
        s.add_turn(Role::User, "delete me", None, 11).unwrap();
        s.pin_recent(1).unwrap(); // pins "delete me" (most recent) ... pin the right one
        // clean everything older than 100
        let removed = s.clean_old_turns(100).unwrap();
        assert_eq!(removed, 1); // only the unpinned one
    }

    #[test]
    fn forget_topic_keeps_important() {
        let mut s = store();
        s.remember(MemoryKind::Semantic, "secret password note", true, None, 1).unwrap();
        s.remember(MemoryKind::Episodic, "password reset chatter", false, None, 2).unwrap();
        let removed = s.forget(Some("password")).unwrap();
        assert_eq!(removed, 1); // important one survives
    }

    #[test]
    fn forget_everything_keeps_important() {
        let mut s = store();
        s.remember(MemoryKind::Semantic, "important fact", true, None, 1).unwrap();
        s.remember(MemoryKind::Episodic, "trivia", false, None, 2).unwrap();
        let removed = s.forget(None).unwrap();
        assert_eq!(removed, 1);
    }
}
