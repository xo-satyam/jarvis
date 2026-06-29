//! Vision tools — the "eyes" reflex layer (Smart Vision Plan).
//!
//! Three-layer pipeline:
//!   1. Context classifier — app name + URL → ContextKind (<10ms, no model).
//!   2. Targeted extractor — OCR + Accessibility (fast path).
//!   3. Vision brain — LLaVA with context-aware prompt (deep path).
//!
//! Screen capture uses native macOS APIs via `xcap` — no temp files, no CLI,
//! real-time pixel access (~5ms per frame, stays in memory).

#[cfg(target_os = "macos")]
use std::process::Command;
use std::time::Duration;

use once_cell::sync::OnceCell;

use super::{Tool, ToolArgs, ToolOutput};
use crate::error::Result;
use crate::safety::ToolRisk;
use crate::vision::classifier::{classify_screen, ContextKind};
use crate::vision::prompt::{build_vision_prompt, ScreenContext};
use crate::vision::ScreenFrame;

fn read_only() -> ToolRisk {
    ToolRisk { base: 0.1, destructive: false }
}

/// Commands that actually capture the screen (gated by the privacy setting).
pub const CAPTURE_COMMANDS: &[&str] =
    &["vision.screen_text", "vision.screen_error", "vision.describe"];

// ---------------- macOS TCC permission preflight ----------------
//
// On macOS a process WITHOUT Screen Recording permission still gets a frame from
// CGDisplayCreateImage — a black or wallpaper-only one — with NO error. Feeding
// that to LLaVA produces confident hallucinations ("made-up answers"). We
// preflight the permission so we can refuse honestly instead of guessing.
#[cfg(target_os = "macos")]
pub mod macos_perms {
    use std::sync::atomic::{AtomicBool, Ordering};

    // CoreGraphics screen-capture access (macOS 10.15+). Not exposed by the
    // `core-graphics` crate, so we link the symbols directly. The framework is
    // already linked transitively via `xcap`.
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn CGRequestScreenCaptureAccess() -> bool;
    }
    // AXIsProcessTrusted() reports Accessibility (synthetic keystrokes / window
    // reads). Lives in the ApplicationServices umbrella framework.
    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> bool;
    }

    /// True if this process already holds Screen Recording permission.
    pub fn screen_recording_granted() -> bool {
        unsafe { CGPreflightScreenCaptureAccess() }
    }

    /// True if this process is a trusted Accessibility client.
    pub fn accessibility_granted() -> bool {
        unsafe { AXIsProcessTrusted() }
    }

    /// Ask macOS to register us in (and prompt for) the Screen Recording list.
    /// Idempotent; only the first call surfaces the system dialog. We fire it at
    /// most once so a denied user isn't nagged on every frame.
    pub fn request_screen_recording_once() {
        static ASKED: AtomicBool = AtomicBool::new(false);
        if !ASKED.swap(true, Ordering::SeqCst) {
            unsafe {
                CGRequestScreenCaptureAccess();
            }
        }
    }
}

/// Honest, actionable message shown when we can't actually see the screen —
/// returned in place of a hallucinated description.
#[cfg(target_os = "macos")]
const NO_SCREEN_PERMISSION_MSG: &str =
    "I can't see your screen yet, sir. Please grant JARVIS (or your terminal, if \
     you launched me from one) Screen Recording permission in System Settings → \
     Privacy & Security → Screen Recording, then quit and reopen me.";

// ---------------- active app / window ----------------

/// Get the frontmost app name, window title, and (for browsers) URL.
/// Uses macOS Accessibility API via osascript.
#[cfg(target_os = "macos")]
pub fn active_app_info() -> Option<(String, String)> {
    let script = r#"tell application "System Events"
 set p to first application process whose frontmost is true
 set appName to name of p
 try
   set winName to name of front window of p
 on error
   set winName to ""
 end try
 return appName & "||" & winName
end tell"#;
    osascript(script).and_then(|out| {
        let (app, title) = out.split_once("||").unwrap_or((&out, ""));
        Some((app.trim().to_string(), title.trim().to_string()))
    })
}

/// Get the URL of the active tab/document for a supported browser (Smart Vision
/// Plan, Layer 2). Safari and the Chromium family (Chrome/Brave/Edge/Arc/…)
/// expose it via AppleScript; other apps return None (→ classified by app name
/// alone). This is what lets JARVIS tell YouTube from a blog post.
#[cfg(target_os = "macos")]
pub fn active_browser_url(app_name: &str) -> Option<String> {
    let app = app_name.to_lowercase();
    let script = if app.contains("safari") {
        "tell application \"Safari\" to return URL of front document".to_string()
    } else if app.contains("chrome")
        || app.contains("brave")
        || app.contains("edge")
        || app.contains("arc")
        || app.contains("chromium")
        || app.contains("vivaldi")
        || app.contains("opera")
    {
        // The Chromium family shares one scripting dictionary.
        format!("tell application \"{app_name}\" to return URL of active tab of front window")
    } else {
        return None; // Firefox & non-browsers: no scriptable URL.
    };
    osascript(&script)
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty() && u.contains("://"))
}

pub struct ActiveAppTool;
impl Tool for ActiveAppTool {
    fn command(&self) -> &'static str {
        "vision.active_app"
    }
    fn risk(&self) -> ToolRisk {
        read_only()
    }
    fn execute(&self, _a: &ToolArgs) -> Result<ToolOutput> {
        #[cfg(target_os = "macos")]
        {
            if let Some((app, title)) = active_app_info() {
                let msg = if title.is_empty() {
                    format!("You're in {}, sir.", app)
                } else {
                    format!("You're in {} — {}, sir.", app, title)
                };
                return Ok(ToolOutput::ok(msg));
            }
            return Ok(ToolOutput::unverified("I couldn't read the active window, sir."));
        }
        #[cfg(not(target_os = "macos"))]
        Ok(ToolOutput::unverified("Active-app detection isn't wired on this OS yet, sir."))
    }
}

// ---------------- read selection ----------------

pub struct ReadSelectionTool;
impl Tool for ReadSelectionTool {
    fn command(&self) -> &'static str {
        "vision.read_selection"
    }
    fn risk(&self) -> ToolRisk {
        read_only()
    }
    fn execute(&self, _a: &ToolArgs) -> Result<ToolOutput> {
        #[cfg(target_os = "macos")]
        {
            // Sending ⌘C needs Accessibility. Without it the keystroke silently
            // no-ops and pbpaste returns whatever was *already* on the clipboard
            // — i.e. we'd read stale, unrelated text as if it were the selection.
            // Preflight the grant so we fail honestly instead.
            if !macos_perms::accessibility_granted() {
                return Ok(ToolOutput::unverified(
                    "I can't read your selection yet, sir — please grant JARVIS (or your \
                     terminal) Accessibility permission in System Settings → Privacy & \
                     Security → Accessibility.",
                ));
            }
            // Snapshot the clipboard, copy the selection, then confirm it actually
            // changed. If it didn't, nothing was selected (don't read stale text).
            let before = pbpaste();
            osascript(r#"tell application "System Events" to keystroke "c" using command down"#);
            std::thread::sleep(std::time::Duration::from_millis(200));
            let after = pbpaste();
            if after.trim().is_empty() || after == before {
                return Ok(ToolOutput::ok("I don't see any selected text, sir."));
            }
            let spoken = truncate(&after, 600);
            return Ok(ToolOutput::ok(spoken));
        }
        #[cfg(not(target_os = "macos"))]
        Ok(ToolOutput::unverified("Reading selection isn't wired on this OS yet, sir."))
    }
}

// ---------------- full-screen OCR ----------------

pub struct ScreenTextTool;
impl Tool for ScreenTextTool {
    fn command(&self) -> &'static str {
        "vision.screen_text"
    }
    fn risk(&self) -> ToolRisk {
        read_only()
    }
    fn execute(&self, _a: &ToolArgs) -> Result<ToolOutput> {
        match capture_and_ocr() {
            Ok(text) if text.trim().is_empty() => {
                Ok(ToolOutput::ok("I can see the screen but found no readable text, sir."))
            }
            Ok(text) => Ok(ToolOutput::ok(format!("Here's what I can read, sir: {}", truncate(&text, 800)))),
            Err(msg) => Ok(ToolOutput::unverified(msg)),
        }
    }
}

// ---------------- screen error explainer ----------------

pub struct ScreenErrorTool;
impl Tool for ScreenErrorTool {
    fn command(&self) -> &'static str {
        "vision.screen_error"
    }
    fn risk(&self) -> ToolRisk {
        read_only()
    }
    fn execute(&self, _a: &ToolArgs) -> Result<ToolOutput> {
        match capture_and_ocr() {
            Ok(text) => {
                let fp = crate::vision::fast_path(&text);
                if let Some(answer) = fp.instant_answer {
                    Ok(ToolOutput::ok(answer))
                } else {
                    Ok(ToolOutput::ok("I don't see an obvious error on screen, sir."))
                }
            }
            Err(msg) => Ok(ToolOutput::unverified(msg)),
        }
    }
}

// ---------------- vision brain (LLaVA, Plan §3) ----------------

/// Deep screen understanding: capture the frame and hand it to a local vision
/// model (LLaVA via Ollama) with a context-aware prompt. Uses three layers:
/// 1. Context classifier → app + URL → ContextKind.
/// 2. Context-aware prompt → tells LLaVA what to focus on.
/// 3. LLaVA inference → natural-language answer.
pub struct DescribeScreenTool;
impl Tool for DescribeScreenTool {
    fn command(&self) -> &'static str {
        "vision.describe"
    }
    fn risk(&self) -> ToolRisk {
        read_only()
    }
    fn execute(&self, a: &ToolArgs) -> Result<ToolOutput> {
        let question = a
            .text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("What is on my screen right now?");
        #[cfg(target_os = "macos")]
        {
            // Layer 1: classify screen context from app info + browser URL.
            let (_ctx, screen_ctx) = build_screen_context();
            let is_override = is_full_describe_mode(question);

            // Layer 2: targeted fast path — answer in <1s from window metadata
            // or OCR when the content is plain text (video title, code file,
            // terminal error). Skipped in override mode, which always goes deep.
            if !is_override {
                if let Some(answer) = try_fast_answer(&screen_ctx) {
                    return Ok(ToolOutput::ok(answer));
                }
            }

            // Layer 3: capture + LLaVA with context-aware prompt.
            match capture_png_bytes() {
                Ok(png) => {
                    let prompt = if is_override {
                        crate::vision::prompt::build_full_screen_prompt(&screen_ctx, question)
                    } else {
                        build_vision_prompt(&screen_ctx, question)
                    };
                    match describe_via_llava(&png, &prompt) {
                        Ok(answer) => Ok(ToolOutput::ok(answer)),
                        Err(msg) => Ok(ToolOutput::unverified(msg)),
                    }
                }
                Err(msg) => Ok(ToolOutput::unverified(msg)),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = question;
            Ok(ToolOutput::unverified("Screen vision isn't wired on this OS yet, sir."))
        }
    }
}

/// Build the screen context from the active app's info.
/// Returns the ContextKind for classification and the full ScreenContext.
#[cfg(target_os = "macos")]
fn build_screen_context() -> (ContextKind, ScreenContext) {
    let (app_name, window_title) = active_app_info().unwrap_or_default();
    let url = active_browser_url(&app_name);
    let kind = classify_screen(&app_name, &window_title, url.as_deref());
    let ctx = ScreenContext {
        kind,
        app_name,
        url,
        window_title,
    };
    (kind, ctx)
}

/// Targeted content extraction (Smart Vision Plan, Layer 2) — a sub-second
/// answer that never wakes the vision model. Returns None when the content is
/// genuinely visual (article/chart/image/document) and needs LLaVA.
#[cfg(target_os = "macos")]
fn try_fast_answer(ctx: &ScreenContext) -> Option<String> {
    match ctx.kind {
        // Browser video: the tab title IS the video title.
        ContextKind::Video => {
            let title = clean_browser_title(&ctx.window_title);
            (!title.is_empty()).then(|| format!("You're watching \"{title}\", sir."))
        }
        // Code editor: the window title carries the file name.
        ContextKind::Code => {
            let file = ctx
                .window_title
                .split(['—', '|'])
                .next()
                .map(|s| s.trim())
                .unwrap_or("");
            // Guard against the whole title being one long string.
            (!file.is_empty() && file.chars().count() <= 60)
                .then(|| format!("You're working in {file}, sir."))
        }
        // Terminal / dialog: OCR is plain text — surface an instant error/dialog
        // readout when one is present, else fall through to LLaVA.
        ContextKind::Terminal | ContextKind::Dialog => {
            let text = screen_ocr_text()?;
            crate::vision::fast_path(&text).instant_answer
        }
        _ => None,
    }
}

/// Strip the trailing site suffix browsers append to a tab title
/// ("How Transformers Work - YouTube" → "How Transformers Work").
fn clean_browser_title(title: &str) -> String {
    let t = title.trim();
    for sep in [" - ", " — ", " | "] {
        if let Some(idx) = t.rfind(sep) {
            let (head, tail) = t.split_at(idx);
            let site = tail.trim_start_matches(sep).to_lowercase();
            const SITES: &[&str] =
                &["youtube", "vimeo", "twitch", "netflix", "hulu", "youtube music"];
            if SITES.iter().any(|s| site.starts_with(s)) {
                return head.trim().to_string();
            }
        }
    }
    t.to_string()
}

/// Check if the user wants full-screen description (override mode).
fn is_full_describe_mode(query: &str) -> bool {
    let q = query.to_lowercase();
    q.contains("explain everything")
        || q.contains("describe the whole screen")
        || q.contains("describe everything")
        || q.contains("full screen")
}

/// Dedicated HTTP client for vision inference — longer timeout than the shared
/// one, since LLaVA on CPU can take 10–20s ("one Client, always" per use-site).
fn vision_client() -> &'static reqwest::blocking::Client {
    static C: OnceCell<reqwest::blocking::Client> = OnceCell::new();
    C.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(180))
            .build()
            .expect("build vision http client")
    })
}

/// Send a PNG frame + context-aware prompt to LLaVA via Ollama.
/// `prompt` is the pre-built context-aware prompt from `build_vision_prompt`.
/// Returns a clear degraded message (never a hard error) when Ollama or the
/// model is unavailable, so JARVIS stays usable offline.
fn describe_via_llava(png: &[u8], prompt: &str) -> std::result::Result<String, String> {
    let host =
        std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
    let model = std::env::var("JARVIS_VISION_MODEL").unwrap_or_else(|_| "llava".into());
    let body = serde_json::json!({
        "model": model,
        "prompt": prompt,
        "images": [base64_encode(png)],
        "stream": false,
        "options": { "temperature": 0.2 }
    });
    let resp = vision_client()
        .post(format!("{host}/api/generate"))
        .json(&body)
        .send();
    match resp {
        Ok(r) if r.status().is_success() => {
            let v: serde_json::Value = r.json().unwrap_or_default();
            let text = v["response"].as_str().unwrap_or("").trim().to_string();
            if text.is_empty() {
                Err("I looked, but couldn't make sense of the screen, sir.".into())
            } else {
                Ok(text)
            }
        }
        Ok(r) => Err(format!(
            "My vision model returned an error (HTTP {}), sir. Is the '{model}' model pulled? \
             Run `ollama pull {model}`.",
            r.status()
        )),
        Err(_) => Err(format!(
            "I can see once a local vision model is running, sir. \
             Install Ollama and run `ollama pull {model}` to enable it."
        )),
    }
}

/// Minimal standard-alphabet base64 (no padding tricks) — keeps the eyes
/// dependency-free and $0. Used only to inline a PNG into the Ollama request.
fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

/// Capture the screen to in-memory RGBA pixels using native macOS APIs
/// (via `xcap`, which calls CGDisplayCreateImage under the hood).
/// Fast (~5ms), no disk I/O, no temp files. Returns (width, height, RGBA bytes).
#[cfg(target_os = "macos")]
fn capture_rgba() -> std::result::Result<(u32, u32, Vec<u8>), String> {
    use xcap::Monitor;
    // Preflight: macOS hands back a blank frame (no error) without this grant.
    // Refuse up front so we never reason on an image we didn't really capture.
    if !macos_perms::screen_recording_granted() {
        macos_perms::request_screen_recording_once();
        return Err(NO_SCREEN_PERMISSION_MSG.into());
    }
    let monitors = Monitor::all().map_err(|e| {
        format!("Screen capture failed: {e}. Please grant Screen Recording permission in System Settings.")
    })?;
    let primary = monitors
        .into_iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .ok_or("I couldn't find the primary display, sir.")?;
    let image = primary
        .capture_image()
        .map_err(|e| format!("Screen capture failed: {e}"))?;
    let (w, h, rgba) = (image.width(), image.height(), image.into_raw());
    // Belt-and-suspenders: even with the grant reported, a genuinely blank
    // (solid-color) frame means the capture didn't represent the real screen —
    // don't pass it on to OCR/LLaVA where it would be hallucinated over.
    if frame_is_blank(w, h, &rgba) {
        return Err(NO_SCREEN_PERMISSION_MSG.into());
    }
    Ok((w, h, rgba))
}

/// Is the captured frame effectively a single flat color? Computed from the 8×8
/// luma grid's variance. A real screen always carries some structure (menu bar,
/// cursor, window chrome), so near-zero variance signals a failed/blank capture
/// rather than legitimate content. Threshold is deliberately tiny to avoid false
/// positives on dark full-screen apps.
fn frame_is_blank(width: u32, height: u32, rgba: &[u8]) -> bool {
    let luma = rgba_to_luma_8x8(width, height, rgba);
    let n = luma.len() as i64;
    let mean = luma.iter().map(|&v| v as i64).sum::<i64>() / n;
    let var = luma.iter().map(|&v| (v as i64 - mean).pow(2)).sum::<i64>() / n;
    var < 4 // stddev < 2 over a 0..255 range → essentially a flat frame
}

/// Downscale RGBA pixels so the longest side is ≤ 1280px (720p-class).
/// Keeps inference fast while preserving enough detail.
fn downscale_rgba(width: u32, height: u32, rgba: &[u8], max_dim: u32) -> (u32, u32, Vec<u8>) {
    let max_current = width.max(height);
    if max_current <= max_dim {
        return (width, height, rgba.to_vec());
    }
    let ratio = max_dim as f64 / max_current as f64;
    let new_w = (width as f64 * ratio) as u32;
    let new_h = (height as f64 * ratio) as u32;
    let mut out = vec![0u8; (new_w * new_h * 4) as usize];
    for ny in 0..new_h {
        for nx in 0..new_w {
            let ox = (nx as f64 / ratio) as u32;
            let oy = (ny as f64 / ratio) as u32;
            let oi = (oy * width + ox) as usize * 4;
            let ni = (ny * new_w + nx) as usize * 4;
            if oi + 3 < rgba.len() && ni + 3 < out.len() {
                out[ni] = rgba[oi];
                out[ni + 1] = rgba[oi + 1];
                out[ni + 2] = rgba[oi + 2];
                out[ni + 3] = rgba[oi + 3];
            }
        }
    }
    (new_w, new_h, out)
}

/// Capture the screen to a downscaled PNG in memory (no temp files).
#[cfg(target_os = "macos")]
fn capture_png_bytes() -> std::result::Result<Vec<u8>, String> {
    let (width, height, rgba) = capture_rgba()?;
    let (w, h, downscaled) = downscale_rgba(width, height, &rgba, 1280);
    let img = image::RgbaImage::from_raw(w, h, downscaled)
        .ok_or("Failed to create image from captured pixels, sir.")?;
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| format!("PNG encoding failed: {e}"))?;
    Ok(png)
}

/// Capture a real-time screen frame (full resolution) — returns the raw RGBA
/// pixels for in-memory processing. Not written to disk.
#[cfg(target_os = "macos")]
pub fn capture_frame_raw() -> Option<ScreenFrame> {
    let (width, height, rgba) = capture_rgba().ok()?;
    Some(ScreenFrame { width, height, rgba })
}

#[cfg(not(target_os = "macos"))]
fn capture_png_bytes() -> std::result::Result<Vec<u8>, String> {
    Err("Screen capture isn't wired on this OS yet, sir.".into())
}

#[cfg(not(target_os = "macos"))]
pub fn capture_frame_raw() -> Option<ScreenFrame> {
    None
}

// ---------------- helpers ----------------

/// Public OCR wrapper for the ambient eye: capture → OCR → text (or None).
pub fn screen_ocr_text() -> Option<String> {
    capture_and_ocr().ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

/// Downsample full-resolution RGBA pixels to an 8×8 luma array for
/// perceptual hashing. Pure computation — no disk I/O.
fn rgba_to_luma_8x8(width: u32, height: u32, rgba: &[u8]) -> [u8; 64] {
    let mut luma = [0u8; 64];
    for iy in 0..8 {
        let y0 = (iy as u64 * height as u64 / 8) as u32;
        let y1 = (((iy + 1) as u64 * height as u64 / 8) as u32).min(height);
        for ix in 0..8 {
            let x0 = (ix as u64 * width as u64 / 8) as u32;
            let x1 = (((ix + 1) as u64 * width as u64 / 8) as u32).min(width);
            let mut sum_r = 0u64;
            let mut sum_g = 0u64;
            let mut sum_b = 0u64;
            let mut count = 0u64;
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * width + x) as usize * 4;
                    if i + 3 < rgba.len() {
                        sum_r += rgba[i] as u64;
                        sum_g += rgba[i + 1] as u64;
                        sum_b += rgba[i + 2] as u64;
                        count += 1;
                    }
                }
            }
            if count > 0 {
                let r = (sum_r / count) as u32;
                let g = (sum_g / count) as u32;
                let b = (sum_b / count) as u32;
                luma[iy * 8 + ix] = ((r * 30 + g * 59 + b * 11) / 100) as u8;
            }
        }
    }
    luma
}

/// Capture a tiny 8×8 perceptual hash fingerprint for the ambient eye (Plan §4).
/// Pure in-memory — no temp files, no CLI tools.
#[cfg(target_os = "macos")]
pub fn capture_fingerprint() -> Option<u64> {
    let (width, height, rgba) = capture_rgba().ok()?;
    let luma = rgba_to_luma_8x8(width, height, &rgba);
    Some(crate::vision::average_hash(&luma))
}

#[cfg(not(target_os = "macos"))]
pub fn capture_fingerprint() -> Option<u64> {
    None
}

/// Read the current clipboard text (empty string on failure).
#[cfg(target_os = "macos")]
fn pbpaste() -> String {
    Command::new("pbpaste")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

#[cfg(target_os = "macos")]
pub(crate) fn osascript(script: &str) -> Option<String> {
    let o = Command::new("osascript").arg("-e").arg(script).output().ok()?;
    let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
    if t.is_empty() {
        None
    } else {
        Some(t)
    }
}

/// Capture the screen to in-memory RGBA, encode to PNG, pipe to `tesseract
/// stdin stdout` — no temp files on disk.
/// Returns Err(message) with user guidance when a dependency/permission blocks.
#[cfg(target_os = "macos")]
fn capture_and_ocr() -> std::result::Result<String, String> {
    use std::io::Write;
    // tesseract present?
    if Command::new("tesseract").arg("--version").output().is_err() {
        return Err("I need an OCR engine to read the screen, sir — run `brew install tesseract`.".into());
    }
    let png_bytes = capture_png_bytes()?;
    let mut child = Command::new("tesseract")
        .arg("stdin")
        .arg("stdout")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("OCR process failed: {e}"))?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&png_bytes)
        .map_err(|e| format!("pipe to tesseract failed: {e}"))?;
    let out = child
        .wait_with_output()
        .map_err(|e| format!("OCR failed: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(not(target_os = "macos"))]
fn capture_and_ocr() -> std::result::Result<String, String> {
    Err("Screen reading isn't wired on this OS yet, sir.".into())
}

fn truncate(s: &str, max: usize) -> String {
    let clean = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= max {
        clean
    } else {
        let cut: String = clean.chars().take(max).collect();
        format!("{cut}…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_collapses_and_caps() {
        assert_eq!(truncate("a   b\nc", 10), "a b c");
        assert!(truncate(&"x ".repeat(500), 20).ends_with('…'));
    }

    #[test]
    fn tools_have_sane_risk() {
        for t in [
            ActiveAppTool.risk(),
            ReadSelectionTool.risk(),
            ScreenTextTool.risk(),
            ScreenErrorTool.risk(),
            DescribeScreenTool.risk(),
        ] {
            assert!(t.base < 0.4); // all read-only / auto
        }
    }

    #[test]
    fn base64_matches_known_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn describe_is_a_capture_command() {
        assert!(CAPTURE_COMMANDS.contains(&"vision.describe"));
    }

    #[test]
    fn blank_frames_are_detected_real_ones_are_not() {
        // A solid black frame (permission-denied capture) → blank.
        let black = vec![0u8; 32 * 32 * 4];
        assert!(frame_is_blank(32, 32, &black));
        // A solid mid-gray frame → still blank (no structure).
        let gray = vec![128u8; 32 * 32 * 4];
        assert!(frame_is_blank(32, 32, &gray));
        // A frame with a bright top half and dark bottom half → real content.
        let mut split = vec![0u8; 32 * 32 * 4];
        for y in 0..16 {
            for x in 0..32 {
                let i = (y * 32 + x) * 4;
                split[i] = 240;
                split[i + 1] = 240;
                split[i + 2] = 240;
                split[i + 3] = 255;
            }
        }
        assert!(!frame_is_blank(32, 32, &split));
    }

    #[test]
    fn browser_title_strips_known_sites() {
        assert_eq!(clean_browser_title("How Transformers Work - YouTube"), "How Transformers Work");
        assert_eq!(clean_browser_title("My Clip — Vimeo"), "My Clip");
        // Non-site separators are left intact (could be part of the real title).
        assert_eq!(clean_browser_title("Rust 1.80 - The Rust Blog"), "Rust 1.80 - The Rust Blog");
        assert_eq!(clean_browser_title("Just a title"), "Just a title");
    }

    /// Live pipeline check (real screen capture) — run with:
    ///   cargo test -p jarvis-core -- --ignored live_
    #[test]
    #[ignore]
    fn live_fingerprint_is_stable_then_parses() {
        let a = capture_fingerprint().expect("capture_fingerprint returned None");
        let b = capture_fingerprint().expect("second capture returned None");
        // Two captures of an idle screen should be identical or nearly so.
        assert!(crate::vision::hamming(a, b) < 10, "idle screen changed too much: {a:x} vs {b:x}");
    }

    #[test]
    #[ignore]
    fn live_ocr_runs() {
        // Just exercises capture → tesseract without asserting content.
        let text = screen_ocr_text();
        println!("OCR captured {} chars", text.as_deref().unwrap_or("").len());
    }

    /// Live vision-brain check: capture → LLaVA via Ollama. Prints the answer
    /// (or the graceful degraded message when Ollama/the model is absent).
    #[test]
    #[ignore]
    fn live_vision_brain() {
        let out = DescribeScreenTool
            .execute(&ToolArgs::text("What is on my screen right now?"))
            .expect("execute");
        println!("BRAIN[verified={}]: {}", out.verified, out.message);
    }
}
