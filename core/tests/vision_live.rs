//! Live, end-to-end vision tests (real screen capture + real LLaVA via Ollama).
//!
//! These are `#[ignore]`d because they need a GUI session with Screen-Recording
//! permission and a running Ollama with a vision model. Run on a Mac with:
//!
//!   JARVIS_VISION_MODEL=moondream \
//!     cargo test -p jarvis-core --test vision_live -- --ignored --nocapture
//!
//! Each test drives the *whole* pipeline: utterance → router → tool → reply.

use std::sync::Arc;

use jarvis_core::{JarvisManager, Settings};

fn manager() -> Arc<JarvisManager> {
    JarvisManager::new(Settings::default(), ":memory:").unwrap()
}

/// True when a reply is the graceful-degraded message rather than a real answer.
fn is_degraded(s: &str) -> bool {
    let s = s.to_lowercase();
    s.contains("install ollama")
        || s.contains("model pulled")
        || s.contains("http")
        || s.contains("disabled in your privacy")
        || s.contains("couldn't capture")
        || s.contains("isn't wired")
}

#[test]
#[ignore]
fn active_app_reports_frontmost() {
    let m = manager();
    let r = m.handle_utterance("what app is this");
    println!("[active_app] {}", r.spoken);
    assert!(!r.spoken.is_empty());
}

#[test]
#[ignore]
fn screen_text_reads_ocr() {
    let m = manager();
    let r = m.handle_utterance("read my screen");
    println!("[screen_text] {}", r.spoken);
    assert!(!is_degraded(&r.spoken), "OCR path degraded: {}", r.spoken);
}

#[test]
#[ignore]
fn screen_error_classifies() {
    let m = manager();
    let r = m.handle_utterance("read this error");
    println!("[screen_error] {}", r.spoken);
    assert!(!r.spoken.is_empty());
}

#[test]
#[ignore]
fn brain_describes_screen() {
    let m = manager();
    let r = m.handle_utterance("what's on my screen");
    println!("[brain/describe] {}", r.spoken);
    assert!(!is_degraded(&r.spoken), "vision brain degraded: {}", r.spoken);
    assert!(r.spoken.len() > 15, "description too short: {}", r.spoken);
}

#[test]
#[ignore]
fn brain_describe_image_phrasing() {
    let m = manager();
    let r = m.handle_utterance("describe what you see on screen");
    println!("[brain/describe-image] {}", r.spoken);
    assert!(!is_degraded(&r.spoken), "vision brain degraded: {}", r.spoken);
}

#[test]
#[ignore]
fn brain_find_element_phrasing() {
    let m = manager();
    let r = m.handle_utterance("find the close button on screen");
    println!("[brain/find] {}", r.spoken);
    assert!(!is_degraded(&r.spoken), "vision brain degraded: {}", r.spoken);
}

#[test]
#[ignore]
fn ambient_toggle_and_tick() {
    let m = manager();
    assert!(!m.ambient_enabled(), "ambient should default OFF");
    let on = m.handle_utterance("keep an eye on my screen");
    println!("[ambient on] {}", on.spoken);
    assert!(m.ambient_enabled(), "watch command should enable the eye");

    // A tick seeds the baseline, a second compares — neither should panic.
    m.ambient_tick();
    m.ambient_tick();

    let off = m.handle_utterance("stop watching");
    println!("[ambient off] {}", off.spoken);
    assert!(!m.ambient_enabled(), "stop command should disable the eye");
}
