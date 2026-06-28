use std::sync::Mutex;
use std::collections::VecDeque;

use once_cell::sync::OnceCell;

use super::intent::ResearchTrigger;

pub struct ResearchContext {
    pub topic: String,
    pub trigger: ResearchTrigger,
    pub selected_text: Option<String>,
    pub screen_text: Option<String>,
    pub active_app: Option<String>,
    pub conversation_history: Vec<String>,
}

static CONVERSATION_LOG: OnceCell<Mutex<VecDeque<String>>> = OnceCell::new();

fn conversation_log() -> &'static Mutex<VecDeque<String>> {
    CONVERSATION_LOG.get_or_init(|| Mutex::new(VecDeque::with_capacity(10)))
}

/// Push a new conversation turn (user utterance + assistant reply) for context.
pub fn push_turn(user: &str, assistant: &str) {
    if let Ok(mut log) = conversation_log().lock() {
        log.push_back(format!("User: {user}"));
        log.push_back(format!("Assistant: {assistant}"));
        while log.len() > 10 {
            log.pop_front();
        }
    }
}

/// Clear the conversation history (e.g. on "forget everything").
pub fn clear_history() {
    if let Ok(mut log) = conversation_log().lock() {
        log.clear();
    }
}

fn read_conversation_history() -> Vec<String> {
    if let Ok(log) = conversation_log().lock() {
        log.iter().cloned().collect()
    } else {
        Vec::new()
    }
}

pub fn collect_context(topic: &str, trigger: ResearchTrigger) -> ResearchContext {
    let selected_text = if matches!(trigger, ResearchTrigger::SelectedText) {
        read_selected_text()
    } else {
        None
    };
    let screen_text = None;
    let active_app = get_active_app();
    let conversation_history = read_conversation_history();

    ResearchContext {
        topic: topic.to_string(),
        trigger,
        selected_text,
        screen_text,
        active_app,
        conversation_history,
    }
}

fn read_selected_text() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        crate::tools::vision::osascript(
            r#"tell application "System Events" to keystroke "c" using command down"#,
        );
        std::thread::sleep(std::time::Duration::from_millis(250));
        let out = std::process::Command::new("pbpaste").output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if text.is_empty() { None } else { Some(text) }
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

fn get_active_app() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        crate::tools::vision::active_app_info()
            .map(|(app, _title)| app)
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}
