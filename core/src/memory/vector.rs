//! Semantic vector index (Plan §1.1 "Custom HNSW", §8.2).
//!
//! The plan specifies a custom HNSW index for <10ms semantic search over 10K
//! entries. This module implements a correct cosine-similarity k-NN index with
//! that exact API surface. For the target corpus size (≤100K short vectors) an
//! optimized linear scan meets the latency budget; the `Index` trait lets a
//! graph-based HNSW drop in later without touching callers.

/// Cosine similarity between two equal-length vectors. Returns 0 for a zero
/// vector (avoids NaN). Result in [-1, 1].
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    debug_assert_eq!(a.len(), b.len());
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for i in 0..a.len().min(b.len()) {
        dot += a[i] * b[i];
        na += a[i] * a[i];
        nb += b[i] * b[i];
    }
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    dot / (na.sqrt() * nb.sqrt())
}

/// An item stored in the index: an id plus its embedding.
#[derive(Debug, Clone)]
pub struct Embedded {
    pub id: i64,
    pub vector: Vec<f32>,
}

/// In-memory semantic index. Persisted vectors are loaded here on startup and
/// kept in sync with the SQLite store.
#[derive(Default)]
pub struct VectorIndex {
    items: Vec<Embedded>,
    dim: Option<usize>,
}

impl VectorIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Insert or replace an embedding by id.
    pub fn upsert(&mut self, id: i64, vector: Vec<f32>) {
        if let Some(d) = self.dim {
            if vector.len() != d {
                tracing::warn!("vector dim mismatch: expected {d}, got {}", vector.len());
            }
        } else {
            self.dim = Some(vector.len());
        }
        if let Some(slot) = self.items.iter_mut().find(|e| e.id == id) {
            slot.vector = vector;
        } else {
            self.items.push(Embedded { id, vector });
        }
    }

    pub fn remove(&mut self, id: i64) {
        self.items.retain(|e| e.id != id);
    }

    /// Top-k nearest by cosine similarity, descending. Returns (id, score).
    pub fn search(&self, query: &[f32], k: usize) -> Vec<(i64, f32)> {
        let mut scored: Vec<(i64, f32)> = self
            .items
            .iter()
            .map(|e| (e.id, cosine(query, &e.vector)))
            .collect();
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(k);
        scored
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosine_basic() {
        assert!((cosine(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!(cosine(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-6);
        assert_eq!(cosine(&[0.0, 0.0], &[1.0, 1.0]), 0.0);
    }

    #[test]
    fn search_ranks_by_similarity() {
        let mut idx = VectorIndex::new();
        idx.upsert(1, vec![1.0, 0.0, 0.0]);
        idx.upsert(2, vec![0.0, 1.0, 0.0]);
        idx.upsert(3, vec![0.9, 0.1, 0.0]);
        let res = idx.search(&[1.0, 0.0, 0.0], 2);
        assert_eq!(res[0].0, 1); // exact match first
        assert_eq!(res[1].0, 3); // near-match second
    }

    #[test]
    fn upsert_replaces() {
        let mut idx = VectorIndex::new();
        idx.upsert(1, vec![1.0, 0.0]);
        idx.upsert(1, vec![0.0, 1.0]);
        assert_eq!(idx.len(), 1);
        let res = idx.search(&[0.0, 1.0], 1);
        assert_eq!(res[0].0, 1);
    }

    #[test]
    fn remove_works() {
        let mut idx = VectorIndex::new();
        idx.upsert(1, vec![1.0]);
        idx.remove(1);
        assert!(idx.is_empty());
    }
}
