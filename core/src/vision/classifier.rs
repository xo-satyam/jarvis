//! Context classifier — identify what kind of screen the user is looking at
//! using only app name + URL (zero model cost, <10ms).
//!
//! Layer 1 of the Smart Vision Plan: sets the lens for everything that follows.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextKind {
    Video,
    Article,
    Terminal,
    Code,
    Document,
    FileManager,
    Dialog,
    Chart,
    Image,
    Unknown,
}

impl ContextKind {
    pub fn label(&self) -> &'static str {
        match self {
            ContextKind::Video => "video player",
            ContextKind::Article => "web article or blog post",
            ContextKind::Terminal => "terminal or shell",
            ContextKind::Code => "code editor",
            ContextKind::Document => "PDF or document viewer",
            ContextKind::FileManager => "file manager",
            ContextKind::Dialog => "system dialog or alert box",
            ContextKind::Chart => "data chart or visualisation",
            ContextKind::Image => "image or photo",
            ContextKind::Unknown => "screen",
        }
    }
}

/// Classify the screen context from app name, window title, and optional URL.
/// Pure function — no I/O, no model calls.
pub fn classify_screen(
    app_name: &str,
    window_title: &str,
    url: Option<&str>,
) -> ContextKind {
    let app = app_name.to_lowercase().trim().to_string();
    let title = window_title.to_lowercase().trim().to_string();
    let url_str = url.map(|u| u.to_lowercase()).unwrap_or_default();

    // Browser — classify by URL
    if matches!(app.as_str(), "safari" | "google chrome" | "chrome" | "firefox" | "arc" | "brave browser" | "edge") {
        if url_str.contains("youtube.com") || url_str.contains("vimeo.com")
            || url_str.contains("twitch.tv") || url_str.contains("netflix.com")
            || url_str.contains("hulu.com") || url_str.contains("youtu.be")
        {
            return ContextKind::Video;
        }
        return ContextKind::Article;
    }

    // Terminal
    if matches!(app.as_str(), "terminal" | "iterm2" | "alacritty" | "warp" | "kitty" | "hyper" | "wezterm") {
        return ContextKind::Terminal;
    }

    // Code editors
    if matches!(app.as_str(), "xcode" | "visual studio code" | "vscode" | "cursor" | "zed" | "nova" | "sublime text" | "android studio" | "intellij idea" | "clion" | "pycharm" | "webstorm") {
        return ContextKind::Code;
    }

    // Document / PDF viewers
    if matches!(app.as_str(), "preview" | "skim" | "adobe acrobat" | "adobe acrobat reader" | "foxit reader")
        || title.ends_with(".pdf")
    {
        return ContextKind::Document;
    }

    // File manager
    if app == "finder" || app == "files" || app == "nautilus" || app == "thunar" {
        return ContextKind::FileManager;
    }

    ContextKind::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safari_youtube_is_video() {
        assert_eq!(
            classify_screen("Safari", "YouTube", Some("https://youtube.com/watch?v=abc123")),
            ContextKind::Video
        );
    }

    #[test]
    fn chrome_article_is_article() {
        assert_eq!(
            classify_screen("Google Chrome", "Rust Blog", Some("https://blog.rust-lang.org")),
            ContextKind::Article
        );
    }

    #[test]
    fn terminal_is_terminal() {
        assert_eq!(classify_screen("Terminal", "bash — 80×24", None), ContextKind::Terminal);
        assert_eq!(classify_screen("iTerm2", "zsh", None), ContextKind::Terminal);
    }

    #[test]
    fn xcode_is_code() {
        assert_eq!(classify_screen("Xcode", "main.swift", None), ContextKind::Code);
        assert_eq!(classify_screen("Cursor", "vision.rs", None), ContextKind::Code);
    }

    #[test]
    fn preview_pdf_is_document() {
        assert_eq!(classify_screen("Preview", "plan.pdf", None), ContextKind::Document);
    }

    #[test]
    fn finder_is_file_manager() {
        assert_eq!(classify_screen("Finder", "Documents", None), ContextKind::FileManager);
    }

    #[test]
    fn unknown_falls_through() {
        assert_eq!(classify_screen("Chess", "Chess", None), ContextKind::Unknown);
    }

    #[test]
    fn case_insensitive() {
        assert_eq!(classify_screen("SAFARI", "YOUTUBE", Some("YOUTUBE.COM")), ContextKind::Video);
    }
}
