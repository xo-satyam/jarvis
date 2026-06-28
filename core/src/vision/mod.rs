//! Screen understanding (Plan §3.4).
//!
//! Three layers from the Smart Vision Plan:
//!   1. Context classifier — app name + URL → ContextKind (<10ms, no model).
//!   2. Prompt builder — context-aware LLaVA prompt.
//!   3. Fast path — OCR → regex classify ERROR/DIALOG/EMPTY/TEXT.
//!
//! Screen capture is OS-specific (behind the platform layer) and kept in memory
//! — never written to disk. All logic in this module is pure and fully tested.

pub mod classifier;
pub mod prompt;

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

// ---------------- ambient eye — perceptual hash (Plan §3 Layer 3) ----------------

/// 64-bit average-hash fingerprint of an 8×8 grayscale thumbnail (row-major
/// luma). Bits are set where a pixel is ≥ the frame mean — cheap (<10ms) and
/// robust to tiny rendering jitter. The ambient watcher downsamples each frame
/// to 64 luma bytes and compares hashes instead of storing screenshots.
pub fn average_hash(luma_8x8: &[u8; 64]) -> u64 {
    let mean = (luma_8x8.iter().map(|&b| b as u32).sum::<u32>() / 64) as u8;
    let mut hash = 0u64;
    for (i, &p) in luma_8x8.iter().enumerate() {
        if p >= mean {
            hash |= 1 << i;
        }
    }
    hash
}

/// Hamming distance between two fingerprints (0 = identical, 64 = inverse).
pub fn hamming(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// Whether two consecutive frames differ enough to warrant a fresh capture +
/// classify (peripheral vision). ≥10/64 flipped bits is a meaningful change —
/// below that is noise (cursor blink, clock tick) and stays silent.
pub fn significant_change(prev: u64, next: u64) -> bool {
    hamming(prev, next) >= 10
}

/// Parse an 8×8 BMP into 64 row-major luma bytes (pure, testable, no I/O).
/// Handles 24-bit (BGR) and 32-bit (BGRA) — `sips` emits 32-bit with a
/// BITMAPV5HEADER, so we read the pixel offset and bit depth from the header
/// rather than assuming them. Orientation/row-order is irrelevant for a hash;
/// an 8px row is 4-byte aligned at either depth, so there's no row padding.
pub fn bmp_8x8_luma(bmp: &[u8]) -> Option<[u8; 64]> {
    if bmp.len() < 30 || &bmp[0..2] != b"BM" {
        return None;
    }
    let offset = u32::from_le_bytes([bmp[10], bmp[11], bmp[12], bmp[13]]) as usize;
    let bpp = (u16::from_le_bytes([bmp[28], bmp[29]]) / 8) as usize; // bytes/pixel
    if bpp != 3 && bpp != 4 {
        return None;
    }
    let pixels = bmp.get(offset..offset + 64 * bpp)?;
    let mut luma = [0u8; 64];
    for (i, px) in pixels.chunks_exact(bpp).enumerate().take(64) {
        let (b, g, r) = (px[0] as u32, px[1] as u32, px[2] as u32);
        luma[i] = ((r * 30 + g * 59 + b * 11) / 100) as u8; // Rec. 601 approx
    }
    Some(luma)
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

    #[test]
    fn identical_frames_are_not_a_change() {
        let frame = [128u8; 64];
        let h = average_hash(&frame);
        assert_eq!(hamming(h, h), 0);
        assert!(!significant_change(h, h));
    }

    /// Build a minimal BMP with the given bit depth and a uniform pixel value.
    fn fake_bmp(bpp_bytes: usize, val: u8) -> Vec<u8> {
        let mut bmp = vec![0u8; 54];
        bmp[0] = b'B';
        bmp[1] = b'M';
        bmp[10] = 54; // pixel-data offset (little-endian u32)
        bmp[28] = (bpp_bytes * 8) as u8; // biBitCount
        bmp.extend(std::iter::repeat_n(val, 64 * bpp_bytes));
        bmp
    }

    #[test]
    fn bmp_luma_handles_24_and_32_bit() {
        // 24-bit (BGR) and 32-bit (BGRA, what sips emits) both yield 64 luma.
        for bpp in [3, 4] {
            let luma = bmp_8x8_luma(&fake_bmp(bpp, 255)).expect("valid bmp");
            assert!(luma.iter().all(|&p| p == 255));
        }
        assert!(bmp_8x8_luma(b"not a bmp").is_none());
        assert!(bmp_8x8_luma(&fake_bmp(2, 0)).is_none()); // 16-bit unsupported
    }

    #[test]
    fn flipped_frame_is_a_significant_change() {
        let mut a = [0u8; 64];
        let mut b = [0u8; 64];
        // Half-lit vs inverse: hashes differ in many bits → significant.
        for i in 0..64 {
            a[i] = if i < 32 { 255 } else { 0 };
            b[i] = if i < 32 { 0 } else { 255 };
        }
        assert!(significant_change(average_hash(&a), average_hash(&b)));
    }
}
