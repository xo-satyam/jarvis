//! Sentence chunker for streaming TTS (Plan §2.2, Piper gotchas).
//!
//! As LLM tokens stream in, accumulate them and emit at sentence boundaries.
//! Short clauses are merged (batch ≥12 chars) to avoid Piper's ~50ms
//! per-chunk overhead and the resulting stutter. This is the logic that lets
//! first audio arrive within 100ms of the first sentence.

/// Minimum characters before emitting a chunk (merges short clauses).
const MIN_CHUNK_CHARS: usize = 12;
const SENTENCE_ENDERS: &[char] = &['.', '!', '?', '\n'];

#[derive(Default)]
pub struct SentenceChunker {
    buf: String,
}

impl SentenceChunker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed a streamed token/fragment. Returns any complete chunk(s) ready for
    /// TTS. May return multiple if several sentences arrived at once.
    pub fn push(&mut self, fragment: &str) -> Vec<String> {
        self.buf.push_str(fragment);
        let mut out = vec![];
        loop {
            // Find the earliest sentence boundary.
            let Some(idx) = self.buf.find(|c| SENTENCE_ENDERS.contains(&c)) else {
                break;
            };
            let boundary = idx + 1;
            let candidate = self.buf[..boundary].trim().to_string();
            // Merge if too short to be worth a TTS call on its own.
            if candidate.chars().count() < MIN_CHUNK_CHARS {
                // Don't emit yet unless there's clearly more queued past it.
                if self.buf[boundary..].trim().is_empty() {
                    break;
                }
                // Keep accumulating: skip this boundary by checking the next one.
                if let Some(next) = self.buf[boundary..].find(|c| SENTENCE_ENDERS.contains(&c)) {
                    let full_end = boundary + next + 1;
                    let merged = self.buf[..full_end].trim().to_string();
                    out.push(merged);
                    self.buf.replace_range(..full_end, "");
                    continue;
                } else {
                    break;
                }
            }
            out.push(candidate);
            self.buf.replace_range(..boundary, "");
        }
        out
    }

    /// Flush any remaining buffered text (end of stream).
    pub fn flush(&mut self) -> Option<String> {
        let rest = self.buf.trim().to_string();
        self.buf.clear();
        if rest.is_empty() {
            None
        } else {
            Some(rest)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_on_sentence_boundary() {
        let mut c = SentenceChunker::new();
        assert!(c.push("Right away").is_empty());
        let out = c.push(", sir. ");
        assert_eq!(out, vec!["Right away, sir."]);
    }

    #[test]
    fn merges_short_clauses() {
        let mut c = SentenceChunker::new();
        // "Hi." is < 12 chars → should merge with the next sentence.
        let out = c.push("Hi. How are you today?");
        assert_eq!(out, vec!["Hi. How are you today?"]);
    }

    #[test]
    fn handles_multiple_sentences() {
        let mut c = SentenceChunker::new();
        let out = c.push("The weather is clear today. It will stay sunny. ");
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn flush_returns_tail() {
        let mut c = SentenceChunker::new();
        c.push("no terminator yet");
        assert_eq!(c.flush().as_deref(), Some("no terminator yet"));
        assert!(c.flush().is_none());
    }
}
