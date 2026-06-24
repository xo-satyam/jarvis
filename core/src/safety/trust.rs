//! Trust boundary (Plan §6).
//!
//! Rule: if a human didn't speak it in real time, it crosses the trust
//! boundary. Direct user speech = trusted (full tool access). Everything else
//! (web, email, OCR, PDF, calendar) = untrusted (read-only, no chaining).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrustLevel {
    /// Real-time user speech — full tool access.
    Trusted,
    /// External content — read-only tools, exactly one call, no chaining.
    Untrusted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    UserSpeech,
    WebPage,
    EmailBody,
    OcrText,
    PdfText,
    CalendarBody,
}

impl Source {
    pub fn trust(&self) -> TrustLevel {
        match self {
            Source::UserSpeech => TrustLevel::Trusted,
            _ => TrustLevel::Untrusted,
        }
    }
}

/// Read-only tool prefixes permitted for untrusted content.
const READ_ONLY_PREFIXES: &[&str] = &["read", "get", "search", "summarize", "extract", "fetch", "list"];

/// Tracks anti-chaining: an untrusted context gets exactly ONE read-only call.
#[derive(Debug, Default)]
pub struct TrustContext {
    level_untrusted: bool,
    calls_made: u32,
}

impl TrustContext {
    pub fn for_source(source: Source) -> Self {
        TrustContext {
            level_untrusted: source.trust() == TrustLevel::Untrusted,
            calls_made: 0,
        }
    }

    /// Whether a given tool command is allowed in this context.
    /// Records the call if allowed (for anti-chaining accounting).
    pub fn check(&mut self, command: &str) -> Result<(), String> {
        if !self.level_untrusted {
            return Ok(()); // trusted → full access
        }
        // Untrusted: must be read-only.
        let leaf = command.rsplit('.').next().unwrap_or(command);
        let read_only = READ_ONLY_PREFIXES.iter().any(|p| leaf.starts_with(p));
        if !read_only {
            return Err(format!(
                "blocked: untrusted content may not invoke '{command}' (write/execute denied)"
            ));
        }
        // Anti-chaining: only one call.
        if self.calls_made >= 1 {
            return Err(
                "blocked: untrusted content already used its single read-only call (anti-chaining)"
                    .into(),
            );
        }
        self.calls_made += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_speech_is_trusted() {
        assert_eq!(Source::UserSpeech.trust(), TrustLevel::Trusted);
        assert_eq!(Source::WebPage.trust(), TrustLevel::Untrusted);
    }

    #[test]
    fn trusted_allows_anything() {
        let mut c = TrustContext::for_source(Source::UserSpeech);
        assert!(c.check("file.delete").is_ok());
        assert!(c.check("email.send").is_ok());
    }

    #[test]
    fn untrusted_blocks_writes() {
        let mut c = TrustContext::for_source(Source::EmailBody);
        assert!(c.check("file.delete").is_err());
        assert!(c.check("email.send").is_err());
    }

    #[test]
    fn untrusted_allows_one_read_only_call() {
        let mut c = TrustContext::for_source(Source::WebPage);
        assert!(c.check("web.search").is_ok());
    }

    #[test]
    fn anti_chaining_blocks_second_call() {
        let mut c = TrustContext::for_source(Source::WebPage);
        assert!(c.check("file.read").is_ok());
        // second read-only call from same untrusted context → blocked
        assert!(c.check("web.search").is_err());
    }
}
