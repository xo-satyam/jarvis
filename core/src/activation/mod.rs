//! Activation (Plan §2.1, Execution Plan "Activation").
//!
//! Primary: triple-modifier press within a 600ms window. A listen-only event
//! monitor (CGEvent tap / Win hook / X11) timestamps each modifier key-down and
//! feeds it here. This module is the pure ring-buffer detector: it never
//! consumes keystrokes, it only observes the *rhythm*. The OS event tap lives
//! in the Tauri shell behind the `GlobalHotkey` platform trait.

/// Detects three modifier presses within `window_ms`. All events pass through
/// untouched — this is observation only.
pub struct TriplePressDetector {
    window_ms: u64,
    /// Monotonic timestamps (ms) of recent presses, newest last.
    timestamps: Vec<u64>,
}

impl TriplePressDetector {
    pub fn new(window_ms: u64) -> Self {
        TriplePressDetector { window_ms, timestamps: Vec::with_capacity(4) }
    }

    /// Feed a modifier key-down at monotonic time `now_ms`. Returns true when
    /// three presses have occurred within the window (and clears the buffer).
    pub fn on_press(&mut self, now_ms: u64) -> bool {
        // Drop timestamps older than the window.
        let cutoff = now_ms.saturating_sub(self.window_ms);
        self.timestamps.retain(|&t| t >= cutoff);
        self.timestamps.push(now_ms);
        if self.timestamps.len() >= 3 {
            self.timestamps.clear();
            true
        } else {
            false
        }
    }

    pub fn reset(&mut self) {
        self.timestamps.clear();
    }
}

/// Activation lifecycle states (Execution Plan state machine).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivationState {
    Sleep,
    Awake,
    Listening,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_fast_presses_fire() {
        let mut d = TriplePressDetector::new(600);
        assert!(!d.on_press(0));
        assert!(!d.on_press(200));
        assert!(d.on_press(400)); // 3 within 600ms
    }

    #[test]
    fn slow_presses_do_not_fire() {
        let mut d = TriplePressDetector::new(600);
        assert!(!d.on_press(0));
        assert!(!d.on_press(700)); // first dropped (older than window)
        assert!(!d.on_press(1000)); // only 2 in window
    }

    #[test]
    fn rolling_window_eventually_fires() {
        let mut d = TriplePressDetector::new(600);
        d.on_press(0);
        d.on_press(100);
        d.on_press(2000); // gap resets effective count
        d.on_press(2100);
        assert!(d.on_press(2200)); // three within 2000..2200
    }
}
