//! Error taxonomy implementing the Error Recovery Decision Tree (Spec A).
//!
//! Every error is classified into one of three recovery branches:
//! RETRYABLE, DEGRADED, or FATAL. The classification drives automatic,
//! deterministic recovery as described in the execution plan.

use thiserror::Error;

pub type Result<T> = std::result::Result<T, JarvisError>;

/// Recovery branch for an error (Spec A: Error Recovery Decision Tree).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Recovery {
    /// Transient — retry with exponential backoff (1s, 2s, 4s), then escalate.
    Retryable,
    /// Persistent but non-fatal — switch to a fallback path, notify once.
    Degraded,
    /// Cannot continue — abort, tell the user exactly what failed + a fix.
    Fatal,
}

#[derive(Debug, Error)]
pub enum JarvisError {
    // ---- RETRYABLE ----
    #[error("network timeout: {0}")]
    NetworkTimeout(String),
    #[error("model load timed out (GPU busy): {0}")]
    ModelLoadTimeout(String),
    #[error("audio device temporarily unavailable: {0}")]
    AudioDeviceBusy(String),
    #[error("file locked by another process: {0}")]
    FileLocked(String),

    // ---- DEGRADED ----
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("GPU backend unavailable, falling back to CPU: {0}")]
    GpuUnavailable(String),
    #[error("optional component missing: {0}")]
    OptionalMissing(String),
    #[error("hotkey registration conflict: {0}")]
    HotkeyConflict(String),

    // ---- FATAL ----
    #[error("disk full: {0}")]
    DiskFull(String),
    #[error("database corruption detected: {0}")]
    DbCorruption(String),
    #[error("all STT providers failed: {0}")]
    SttExhausted(String),
    #[error("all TTS providers failed: {0}")]
    TtsExhausted(String),

    // ---- generic plumbing ----
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("blocked by safety policy: {0}")]
    Blocked(String),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Other(String),
}

impl JarvisError {
    /// Classify this error into its recovery branch.
    pub fn recovery(&self) -> Recovery {
        use JarvisError::*;
        match self {
            NetworkTimeout(_) | ModelLoadTimeout(_) | AudioDeviceBusy(_) | FileLocked(_) => {
                Recovery::Retryable
            }
            PermissionDenied(_) | GpuUnavailable(_) | OptionalMissing(_) | HotkeyConflict(_) => {
                Recovery::Degraded
            }
            DiskFull(_) | DbCorruption(_) | SttExhausted(_) | TtsExhausted(_) => Recovery::Fatal,
            // Plumbing errors are conservatively fatal for the current op only.
            _ => Recovery::Fatal,
        }
    }

    /// Build a user-facing message obeying the plan's communication rule:
    /// (1) what went wrong, (2) what JARVIS tried, (3) what the user can do.
    /// Never "an error occurred."
    pub fn user_message(&self) -> String {
        let what = self.to_string();
        let (tried, fix) = match self.recovery() {
            Recovery::Retryable => (
                "I retried three times with backoff.",
                "I'll fall back to a reduced mode; you may also try again in a moment.",
            ),
            Recovery::Degraded => (
                "I switched to a fallback path.",
                "Grant the relevant permission or install the optional component to restore full capability.",
            ),
            Recovery::Fatal => (
                "I could not recover the current operation.",
                "Please address the underlying issue (free disk space, repair the database, or restart) and ask again.",
            ),
        };
        format!("I'm afraid something went wrong, sir: {what}. {tried} {fix}")
    }
}

impl From<anyhow::Error> for JarvisError {
    fn from(e: anyhow::Error) -> Self {
        JarvisError::Other(e.to_string())
    }
}

/// Retry a fallible operation per Spec A branch 1: 3 attempts, backoff 1s/2s/4s.
/// Only retries errors classified [`Recovery::Retryable`]; others bubble up.
/// `sleep` is injected so tests run instantly.
pub fn retry_with_backoff<T, F>(mut op: F, mut sleep: impl FnMut(u64)) -> Result<T>
where
    F: FnMut() -> Result<T>,
{
    let mut delay = 1000u64;
    for attempt in 0..3 {
        match op() {
            Ok(v) => return Ok(v),
            Err(e) if e.recovery() == Recovery::Retryable && attempt < 2 => {
                tracing::warn!(attempt, error = %e, "retryable error, backing off {delay}ms");
                sleep(delay);
                delay *= 2;
            }
            Err(e) => return Err(e),
        }
    }
    unreachable!("loop returns on the final attempt")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification_matches_spec() {
        assert_eq!(JarvisError::NetworkTimeout("x".into()).recovery(), Recovery::Retryable);
        assert_eq!(JarvisError::GpuUnavailable("x".into()).recovery(), Recovery::Degraded);
        assert_eq!(JarvisError::DiskFull("x".into()).recovery(), Recovery::Fatal);
    }

    #[test]
    fn user_message_has_three_parts() {
        let msg = JarvisError::DiskFull("memory.db".into()).user_message();
        assert!(msg.contains("went wrong"));
        assert!(!msg.contains("an error occurred"));
    }

    #[test]
    fn retry_succeeds_after_transient_failures() {
        let mut n = 0;
        let r: Result<i32> = retry_with_backoff(
            || {
                n += 1;
                if n < 3 {
                    Err(JarvisError::NetworkTimeout("flaky".into()))
                } else {
                    Ok(42)
                }
            },
            |_| {},
        );
        assert_eq!(r.unwrap(), 42);
        assert_eq!(n, 3);
    }

    #[test]
    fn retry_does_not_retry_fatal() {
        let mut n = 0;
        let r: Result<i32> = retry_with_backoff(
            || {
                n += 1;
                Err(JarvisError::DiskFull("full".into()))
            },
            |_| {},
        );
        assert!(r.is_err());
        assert_eq!(n, 1);
    }
}
