//! Observability (Plan §13).
//!
//! - One shared `reqwest` client (the "one Client, always" rule).
//! - Metrics: counters, gauges, latency samples with percentile rollups.
//! - Tracing: per-interaction trace ids.
//! - A localhost dashboard served from the std library (no extra web deps),
//!   bound to 127.0.0.1 only, no auth (Plan §13.4).

pub mod dashboard;

use once_cell::sync::OnceCell;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::time::Duration;

use reqwest::blocking::Client;

/// Process-wide HTTP client. Created once, reused everywhere (avoids the
/// connection-pool exhaustion the plan warns about).
pub fn http_client() -> &'static Client {
    static CLIENT: OnceCell<Client> = OnceCell::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .user_agent("JARVIS/0.1.0")
            .timeout(Duration::from_secs(30))
            .build()
            .expect("failed to build HTTP client")
    })
}

/// Performance budgets (Plan §13.5) in milliseconds — used to flag violations.
/// Smart Vision Plan: separate budgets per stage so LLaVA calls don't trigger
/// false warnings.
pub fn budget_ms(stage: &str) -> Option<u64> {
    Some(match stage {
        "hotkey_to_mic" => 20,
        "reflex_match" => 5,
        "action_execute" => 100,
        "stt_finalize" => 500,
        "llm_first_token_3b" => 800,
        "llm_first_token_8b" => 1500,
        "vision_first_token" => 8_000,
        "vision_complete" => 20_000,
        "ocr_extract" => 1_000,
        "screen_capture" => 500,
        "tts_first_audio" => 100,
        _ => return None,
    })
}

#[derive(Default)]
struct MetricsInner {
    counters: HashMap<String, u64>,
    gauges: HashMap<String, f64>,
    latencies: HashMap<String, Vec<u64>>,
    budget_violations: u64,
}

/// Thread-safe metrics registry.
pub struct Metrics {
    inner: Mutex<MetricsInner>,
}

impl Default for Metrics {
    fn default() -> Self {
        Metrics { inner: Mutex::new(MetricsInner::default()) }
    }
}

impl Metrics {
    pub fn global() -> &'static Metrics {
        static M: OnceCell<Metrics> = OnceCell::new();
        M.get_or_init(Metrics::default)
    }

    pub fn incr(&self, name: &str) {
        *self.inner.lock().counters.entry(name.to_string()).or_insert(0) += 1;
    }

    pub fn set_gauge(&self, name: &str, value: f64) {
        self.inner.lock().gauges.insert(name.to_string(), value);
    }

    /// Record a latency sample for `stage`; flags a budget violation if over.
    pub fn record_latency(&self, stage: &str, ms: u64) {
        let mut g = self.inner.lock();
        g.latencies.entry(stage.to_string()).or_default().push(ms);
        if let Some(budget) = budget_ms(stage) {
            if ms > budget {
                g.budget_violations += 1;
                tracing::warn!(stage, ms, budget, "latency budget exceeded");
            }
        }
    }

    /// Percentile (0..=100) of recorded latencies for a stage.
    pub fn percentile(&self, stage: &str, p: u8) -> Option<u64> {
        let g = self.inner.lock();
        let mut v = g.latencies.get(stage)?.clone();
        if v.is_empty() {
            return None;
        }
        v.sort_unstable();
        let idx = ((p as f64 / 100.0) * (v.len() - 1) as f64).round() as usize;
        Some(v[idx])
    }

    pub fn counter(&self, name: &str) -> u64 {
        self.inner.lock().counters.get(name).copied().unwrap_or(0)
    }

    pub fn budget_violations(&self) -> u64 {
        self.inner.lock().budget_violations
    }

    /// Snapshot as JSON for the dashboard.
    pub fn snapshot_json(&self) -> serde_json::Value {
        let g = self.inner.lock();
        let mut lat = serde_json::Map::new();
        for (stage, samples) in &g.latencies {
            if samples.is_empty() {
                continue;
            }
            let mut s = samples.clone();
            s.sort_unstable();
            let pct = |p: f64| s[((p * (s.len() - 1) as f64).round()) as usize];
            lat.insert(
                stage.clone(),
                serde_json::json!({"p50": pct(0.5), "p95": pct(0.95), "count": s.len()}),
            );
        }
        serde_json::json!({
            "counters": g.counters,
            "gauges": g.gauges,
            "latencies": lat,
            "budget_violations": g.budget_violations,
        })
    }
}

/// A simple interaction trace id (uuid v4).
pub fn new_trace_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_client_is_singleton() {
        let a = http_client() as *const _;
        let b = http_client() as *const _;
        assert_eq!(a, b);
    }

    #[test]
    fn counters_and_gauges() {
        let m = Metrics::default();
        m.incr("interactions");
        m.incr("interactions");
        assert_eq!(m.counter("interactions"), 2);
        m.set_gauge("ram_gb", 8.5);
    }

    #[test]
    fn latency_percentiles() {
        let m = Metrics::default();
        for v in [10, 20, 30, 40, 50] {
            m.record_latency("reflex_match", v);
        }
        assert_eq!(m.percentile("reflex_match", 50), Some(30));
        assert_eq!(m.percentile("reflex_match", 100), Some(50));
    }

    #[test]
    fn budget_violation_flagged() {
        let m = Metrics::default();
        m.record_latency("reflex_match", 999); // budget 5ms
        assert_eq!(m.budget_violations(), 1);
    }

    #[test]
    fn snapshot_is_valid_json() {
        let m = Metrics::default();
        m.incr("x");
        m.record_latency("reflex_match", 3);
        let v = m.snapshot_json();
        assert!(v.get("counters").is_some());
    }
}
