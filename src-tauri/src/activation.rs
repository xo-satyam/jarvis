//! Global triple-modifier activation (Plan §2.1).
//!
//! macOS: a **listen-only CGEvent tap on `flagsChanged`** reads the Command
//! modifier and detects three taps within the window. It never consumes or
//! translates keystrokes (avoiding rdev's main-thread `TSMGetInputSourceProperty`
//! crash) — normal ⌘ shortcuts are unaffected.
//! Other platforms: rdev global key listener on Ctrl.

use jarvis_core::activation::TriplePressDetector;

// ---------------- macOS: CGEvent tap ----------------
#[cfg(target_os = "macos")]
pub fn spawn_triple_press<F>(window_ms: u64, on_activate: F)
where
    F: Fn() + Send + Sync + 'static,
{
    use std::sync::Mutex;
    use std::time::Instant;

    use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop};
    use core_graphics::event::{
        CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventType,
        CGEventFlags,
    };

    std::thread::spawn(move || {
        let start = Instant::now();
        let detector = Mutex::new(TriplePressDetector::new(window_ms));
        let prev_cmd = Mutex::new(false);

        let tap = CGEventTap::new(
            CGEventTapLocation::HID,
            CGEventTapPlacement::HeadInsertEventTap,
            CGEventTapOptions::ListenOnly,
            vec![CGEventType::FlagsChanged],
            move |_proxy, _etype, event| {
                let cmd_down = event.get_flags().contains(CGEventFlags::CGEventFlagCommand);
                let mut prev = prev_cmd.lock().unwrap();
                if cmd_down && !*prev {
                    // rising edge → a Command press
                    let now_ms = start.elapsed().as_millis() as u64;
                    if detector.lock().unwrap().on_press(now_ms) {
                        on_activate();
                    }
                }
                *prev = cmd_down;
                None
            },
        );

        match tap {
            Ok(tap) => match tap.mach_port.create_runloop_source(0) {
                Ok(source) => {
                    let run_loop = CFRunLoop::get_current();
                    unsafe {
                        run_loop.add_source(&source, kCFRunLoopCommonModes);
                    }
                    tap.enable();
                    tracing::info!("triple-Command tap active");
                    CFRunLoop::run_current();
                }
                Err(_) => tracing::error!("failed to create event-tap run-loop source"),
            },
            Err(_) => tracing::error!(
                "could not create CGEvent tap — grant Accessibility / Input Monitoring \
                 (System Settings → Privacy & Security) for triple-Command activation. \
                 The Ctrl+Alt+Space hotkey still works without it."
            ),
        }
    });
}

/// macOS: a listen-only CGEvent tap that fires `on_interrupt` once per
/// Option-key rising edge. Used to restart the listening session.
#[cfg(target_os = "macos")]
pub fn spawn_option_key_listener<F>(on_interrupt: F)
where
    F: Fn() + Send + Sync + 'static,
{
    use std::sync::Mutex;

    use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop};
    use core_graphics::event::{
        CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventType,
        CGEventFlags,
    };

    std::thread::spawn(move || {
        let prev_opt = Mutex::new(false);

        let tap = CGEventTap::new(
            CGEventTapLocation::HID,
            CGEventTapPlacement::HeadInsertEventTap,
            CGEventTapOptions::ListenOnly,
            vec![CGEventType::FlagsChanged],
            move |_proxy, _etype, event| {
                let opt_down = event.get_flags().contains(CGEventFlags::CGEventFlagAlternate);
                let mut prev = prev_opt.lock().unwrap();
                if opt_down && !*prev {
                    on_interrupt();
                }
                *prev = opt_down;
                None
            },
        );

        match tap {
            Ok(tap) => match tap.mach_port.create_runloop_source(0) {
                Ok(source) => {
                    let run_loop = CFRunLoop::get_current();
                    unsafe {
                        run_loop.add_source(&source, kCFRunLoopCommonModes);
                    }
                    tap.enable();
                    tracing::info!("Option-key listener active (interrupt+relisten)");
                    CFRunLoop::run_current();
                }
                Err(_) => tracing::error!("failed to create option-key run-loop source"),
            },
            Err(_) => tracing::error!(
                "could not create Option-key CGEvent tap — grant Accessibility / Input Monitoring"
            ),
        }
    });
}

/// Non-macOS stub for the Option key listener.
#[cfg(not(target_os = "macos"))]
pub fn spawn_option_key_listener<F>(_on_interrupt: F)
where
    F: Fn() + Send + Sync + 'static,
{
    tracing::info!("Option-key interrupt listener not available on this OS");
}

// ---------------- Windows / Linux ----------------
// Triple-modifier tapping needs a per-OS event monitor we haven't wired yet
// off macOS; the global hotkey (Ctrl+Alt+Space) is the activation path there.
#[cfg(not(target_os = "macos"))]
pub fn spawn_triple_press<F>(_window_ms: u64, _on_activate: F)
where
    F: Fn() + Send + Sync + 'static,
{
    let _ = TriplePressDetector::new(_window_ms);
    tracing::info!("triple-modifier tap not available on this OS; use the Ctrl+Alt+Space hotkey");
}
