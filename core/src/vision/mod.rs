//! Screen understanding (Plan §3.4).
//!
//! Two-phase: (1) fast on-device OCR → regex classify ERROR/DIALOG/EMPTY/TEXT,
//! answer instantly when a template matches; (2) deep path → llava vision model
//! for "what does this error mean?". Screen capture is OS-specific (behind the
//! platform layer) and held in memory only — never written to disk. The
//! classifier here is pure logic and fully tested.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScreenClass {
    Error,
    Dialog,
    Empty,
    Text,
}

/// Classify OCR-extracted text from a screen capture (fast path).
pub fn classify(ocr_text: &str) -> ScreenClass {
    let t = ocr_text.trim();
    if t.is_empty() {
        return ScreenClass::Empty;
    }
    let low = t.to_lowercase();
    const ERROR_CUES: &[&str] = &[
        "error", "exception", "failed", "fatal", "panic", "traceback",
        "cannot", "denied", "segmentation fault", "stack trace", "errno",
    ];
    const DIALOG_CUES: &[&str] = &[
        "are you sure", "do you want to", "ok", "cancel", "yes", "no",
        "allow", "deny", "save changes", "quit without saving",
    ];
    if ERROR_CUES.iter().any(|c| low.contains(c)) {
        ScreenClass::Error
    } else if DIALOG_CUES.iter().filter(|c| low.contains(**c)).count() >= 2 {
        ScreenClass::Dialog
    } else {
        ScreenClass::Text
    }
}

/// A captured screen frame (RGBA, downscaled to ≤720p, in memory only).
#[derive(Debug, Clone)]
pub struct ScreenFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Result of the fast path. `instant_answer` is Some when a template matched.
#[derive(Debug, Clone)]
pub struct FastPathResult {
    pub class: ScreenClass,
    pub extracted_text: String,
    pub instant_answer: Option<String>,
}

/// Run the fast path on OCR text. Returns an instant answer for common cases.
pub fn fast_path(ocr_text: &str) -> FastPathResult {
    let class = classify(ocr_text);
    let instant_answer = match class {
        ScreenClass::Empty => Some("The screen appears to be empty, sir.".to_string()),
        ScreenClass::Error => {
            // Surface the first error-looking line verbatim for an instant reply.
            ocr_text
                .lines()
                .find(|l| {
                    let l = l.to_lowercase();
                    l.contains("error") || l.contains("exception") || l.contains("failed")
                })
                .map(|l| format!("This looks like an error: \"{}\". Shall I explain it?", l.trim()))
        }
        _ => None,
    };
    FastPathResult { class, extracted_text: ocr_text.to_string(), instant_answer }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_error() {
        assert_eq!(classify("Traceback: NullPointerException at line 42"), ScreenClass::Error);
    }

    #[test]
    fn classifies_dialog() {
        assert_eq!(classify("Are you sure? OK Cancel"), ScreenClass::Dialog);
    }

    #[test]
    fn classifies_empty() {
        assert_eq!(classify("   "), ScreenClass::Empty);
    }

    #[test]
    fn classifies_plain_text() {
        assert_eq!(classify("The quick brown fox"), ScreenClass::Text);
    }

    #[test]
    fn fast_path_gives_instant_error_answer() {
        let r = fast_path("Build failed: error: cannot find symbol");
        assert_eq!(r.class, ScreenClass::Error);
        assert!(r.instant_answer.unwrap().contains("error"));
    }
}
