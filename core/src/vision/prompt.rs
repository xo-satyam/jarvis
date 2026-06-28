//! Context-aware prompt builder for the vision brain (Layer 3).
//!
//! Builds a LLaVA prompt tailored to the detected screen context, so the model
//! focuses on primary content and ignores UI chrome.

use super::classifier::ContextKind;

pub struct ScreenContext {
    pub kind: ContextKind,
    pub app_name: String,
    pub url: Option<String>,
    pub window_title: String,
}

/// Build a context-aware prompt for LLaVA.
/// `user_query` is what the user asked (e.g. "what's on my screen").
/// `context_hint` tells the model what kind of screen it's looking at.
pub fn build_vision_prompt(ctx: &ScreenContext, user_query: &str) -> String {
    let context_hint = match ctx.kind {
        ContextKind::Video =>
            "a video player. Extract: video title, channel name, \
             current timestamp, and playback state (playing or paused). \
             Ignore sidebar, comments, and all navigation.",

        ContextKind::Article =>
            "a web article or blog post. Extract: the headline, \
             and the key point of the currently visible section. \
             Ignore navigation, ads, footer, and sidebar.",

        ContextKind::Terminal =>
            "a terminal or shell. Extract: the last command run \
             and any error message with file name and line number. \
             Ignore all passing output above the error.",

        ContextKind::Code =>
            "a code editor. Extract: the file name, the function \
             or class currently in view, and any visible errors. \
             Ignore status bar, file tree, tabs, and line numbers.",

        ContextKind::Document =>
            "a PDF or document viewer. Extract: the section heading \
             and the key content of the currently visible page area. \
             Ignore toolbar, scroll bar, and page controls.",

        ContextKind::FileManager =>
            "a file manager. Extract: the selected file name, type, \
             size, and modification date. Ignore all other files.",

        ContextKind::Dialog =>
            "a system dialog or alert box. Extract: the exact dialog \
             message and all button options. Ignore everything behind the dialog.",

        ContextKind::Chart =>
            "a data chart or visualisation. Describe: the chart title, \
             what the axes represent, and the key values or trends. \
             Ignore surrounding dashboard UI.",

        ContextKind::Image =>
            "an image or photo. Describe what the image shows. \
             Be specific about the main subject, context, and any \
             text visible within the image itself.",

        ContextKind::Unknown =>
            "a screen. Identify the primary content area (the largest \
             block of meaningful content) and describe only that. \
             Ignore toolbars, menus, sidebars, and navigation.",
    };

    format!(
        "You are JARVIS's vision. You are looking at {}. \
         Respond in 1–3 sentences maximum, addressing the user as 'sir'. \
         Focus ONLY on the primary content — do not list UI elements, \
         buttons, menus, or navigation unless the user specifically asks. \
         The user asks: '{}'",
        context_hint,
        user_query
    )
}

/// Build the override prompt when user says "explain everything on screen".
pub fn build_full_screen_prompt(ctx: &ScreenContext, user_query: &str) -> String {
    let context_hint = match ctx.kind {
        ContextKind::Video =>
            "a video player. Describe the entire screen: first the video \
             title and playback state, then the page layout including UI elements.",

        ContextKind::Article =>
            "a web article. Describe the entire screen layout: first the \
             article content, then visible navigation, sidebar, and other elements.",

        _ =>
            "a screen. Describe the entire screen: first the primary content, \
             then the layout including toolbars, sidebars, menus, and any other UI elements.",
    };

    format!(
        "You are JARVIS's vision. You are looking at {}. \
         Be thorough — describe the full layout. Address the user as 'sir'. \
         The user asks: '{}'",
        context_hint,
        user_query
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video_ctx() -> ScreenContext {
        ScreenContext {
            kind: ContextKind::Video,
            app_name: "Safari".into(),
            url: Some("https://youtube.com/watch?v=abc".into()),
            window_title: "YouTube".into(),
        }
    }

    fn terminal_ctx() -> ScreenContext {
        ScreenContext {
            kind: ContextKind::Terminal,
            app_name: "Terminal".into(),
            url: None,
            window_title: "bash — 80×24".into(),
        }
    }

    #[test]
    fn video_prompt_mentions_video() {
        let p = build_vision_prompt(&video_ctx(), "what's playing");
        assert!(p.contains("video player"));
        assert!(p.contains("playing"));
    }

    #[test]
    fn terminal_prompt_mentions_terminal() {
        let p = build_vision_prompt(&terminal_ctx(), "what's this error");
        assert!(p.contains("terminal"));
        assert!(p.contains("error message"));
    }

    #[test]
    fn full_screen_prompt_has_different_instruction() {
        let n = build_vision_prompt(&video_ctx(), "what's on my screen");
        let f = build_full_screen_prompt(&video_ctx(), "explain everything");
        assert!(f.contains("entire screen") || f.contains("Be thorough"));
        assert!(n.contains("primary content"));
    }

    #[test]
    fn unknown_context_uses_generic_hint() {
        let ctx = ScreenContext {
            kind: ContextKind::Unknown,
            app_name: "Chess".into(),
            url: None,
            window_title: "Chess".into(),
        };
        let p = build_vision_prompt(&ctx, "what do you see");
        assert!(p.contains("primary content area"));
    }
}
