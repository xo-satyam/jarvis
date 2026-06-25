//! Global triple-modifier activation (Plan §2.1, Execution Plan "Activation").
//!
//! A listen-only global key monitor (rdev) feeds the pure `TriplePressDetector`.
//! Three taps of ⌘ (macOS) / Ctrl (Win/Linux) within the window fire activation.
//! Events pass through untouched — normal ⌘/Ctrl shortcuts are unaffected.
//! On macOS this requires Accessibility permission.

use std::time::Instant;

use jarvis_core::activation::TriplePressDetector;

/// Spawn the global key listener thread. `on_activate` runs on the listener
/// thread each time three modifier taps land inside `window_ms`.
pub fn spawn_triple_press<F>(window_ms: u64, mut on_activate: F)
where
    F: FnMut() + Send + 'static,
{
    std::thread::spawn(move || {
        let start = Instant::now();
        let mut detector = TriplePressDetector::new(window_ms);
        let callback = move |event: rdev::Event| {
            if let rdev::EventType::KeyPress(key) = event.event_type {
                if is_activation_modifier(key) {
                    let now_ms = start.elapsed().as_millis() as u64;
                    if detector.on_press(now_ms) {
                        on_activate();
                    }
                }
            }
        };
        if let Err(e) = rdev::listen(callback) {
            tracing::error!(
                "global key listener failed ({:?}) — grant Accessibility permission \
                 (System Settings → Privacy & Security → Accessibility) for triple-tap to work",
                e
            );
        }
    });
}

#[cfg(target_os = "macos")]
fn is_activation_modifier(key: rdev::Key) -> bool {
    matches!(key, rdev::Key::MetaLeft | rdev::Key::MetaRight)
}

#[cfg(not(target_os = "macos"))]
fn is_activation_modifier(key: rdev::Key) -> bool {
    matches!(key, rdev::Key::ControlLeft | rdev::Key::ControlRight)
}
