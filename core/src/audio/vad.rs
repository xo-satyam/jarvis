//! Energy-based Voice Activity Detection (Plan §2.2, whisper.cpp gotchas).
//!
//! Lightweight RMS-energy VAD used for two jobs: (1) trim leading/trailing
//! silence before whisper inference, (2) detect end-of-speech via trailing
//! silence in toggle mode. NOT a wake word — just silence detection.

/// RMS energy of a PCM frame.
pub fn rms(frame: &[f32]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    let sum: f32 = frame.iter().map(|s| s * s).sum();
    (sum / frame.len() as f32).sqrt()
}

pub struct Vad {
    threshold: f32,
    /// Consecutive silent frames seen so far.
    silent_frames: u32,
    /// Frames of trailing silence that mark end-of-speech.
    silence_frames_needed: u32,
    /// Whether we've heard any speech yet (to ignore leading silence).
    heard_speech: bool,
}

impl Vad {
    /// `silence_ms` trailing silence → end of speech. `frame_ms` is the frame
    /// duration (64ms for the default 1024-sample frame at 16kHz).
    pub fn new(threshold: f32, silence_ms: u64, frame_ms: u64) -> Self {
        Vad {
            threshold,
            silent_frames: 0,
            silence_frames_needed: (silence_ms / frame_ms.max(1)).max(1) as u32,
            heard_speech: false,
        }
    }

    /// Default tuned for STT: -40dBFS-ish threshold, 1.5s trailing silence.
    pub fn default_stt() -> Self {
        Vad::new(0.01, 1500, 64)
    }

    pub fn is_speech(&self, frame: &[f32]) -> bool {
        rms(frame) >= self.threshold
    }

    /// Feed a frame; returns true when end-of-speech is detected.
    pub fn push(&mut self, frame: &[f32]) -> bool {
        if self.is_speech(frame) {
            self.heard_speech = true;
            self.silent_frames = 0;
            false
        } else {
            if self.heard_speech {
                self.silent_frames += 1;
            }
            self.heard_speech && self.silent_frames >= self.silence_frames_needed
        }
    }

    pub fn reset(&mut self) {
        self.silent_frames = 0;
        self.heard_speech = false;
    }

    /// Trim leading and trailing silence from a whole buffer before whisper.
    pub fn trim_silence(buffer: &[f32], threshold: f32, frame: usize) -> &[f32] {
        let n = buffer.len();
        if n == 0 {
            return buffer;
        }
        let mut start = 0;
        while start + frame <= n && rms(&buffer[start..start + frame]) < threshold {
            start += frame;
        }
        let mut end = n;
        while end >= start + frame && rms(&buffer[end - frame..end]) < threshold {
            end -= frame;
        }
        &buffer[start..end.max(start)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loud(n: usize) -> Vec<f32> {
        vec![0.5; n]
    }
    fn quiet(n: usize) -> Vec<f32> {
        vec![0.0; n]
    }

    #[test]
    fn rms_quiet_is_zero() {
        assert_eq!(rms(&quiet(100)), 0.0);
        assert!(rms(&loud(100)) > 0.4);
    }

    #[test]
    fn detects_end_of_speech_after_silence() {
        // 64ms frames, need ~3 silent frames for ~200ms silence.
        let mut vad = Vad::new(0.01, 200, 64);
        assert!(!vad.push(&loud(1024))); // speech
        assert!(!vad.push(&quiet(1024))); // 1 silent
        assert!(!vad.push(&quiet(1024))); // 2 silent
        assert!(vad.push(&quiet(1024))); // 3 silent → end
    }

    #[test]
    fn ignores_leading_silence() {
        let mut vad = Vad::new(0.01, 100, 64);
        // silence before any speech never triggers end-of-speech
        assert!(!vad.push(&quiet(1024)));
        assert!(!vad.push(&quiet(1024)));
    }

    #[test]
    fn trim_removes_silence_padding() {
        let mut buf = quiet(1024);
        buf.extend(loud(1024));
        buf.extend(quiet(1024));
        let trimmed = Vad::trim_silence(&buf, 0.01, 1024);
        assert_eq!(trimmed.len(), 1024); // only the loud middle survives
    }
}
