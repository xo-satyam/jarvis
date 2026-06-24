//! Tauri command handlers — the IPC surface the webview invokes.

use std::sync::Arc;

use jarvis_core::{JarvisManager, Settings};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::AppState;

#[derive(Serialize)]
pub struct ReplyDto {
    pub spoken: String,
    pub trace_id: String,
}

#[tauri::command]
pub fn handle_utterance(state: State<AppState>, utterance: String) -> ReplyDto {
    let r = state.manager.handle_utterance(&utterance);
    ReplyDto { spoken: r.spoken, trace_id: r.trace_id }
}

#[tauri::command]
pub fn confirm(state: State<AppState>, affirmative: bool) -> ReplyDto {
    let r = state.manager.handle_confirmation(affirmative);
    ReplyDto { spoken: r.spoken, trace_id: r.trace_id }
}

#[tauri::command]
pub fn get_state(state: State<AppState>) -> jarvis_core::OrbState {
    state.manager.state()
}

#[tauri::command]
pub fn activate(state: State<AppState>) {
    state.manager.activate();
}

#[tauri::command]
pub fn get_settings(state: State<AppState>) -> Settings {
    state.manager.settings.read().clone()
}

#[tauri::command]
pub fn save_settings(state: State<AppState>, settings: Settings) -> Result<(), String> {
    let mut s = settings;
    s.clamp();
    s.save().map_err(|e| e.to_string())?;
    *state.manager.settings.write() = s;
    Ok(())
}

#[tauri::command]
pub fn forget_all(state: State<AppState>) -> ReplyDto {
    // Routed through the utterance pipeline so trust/permission rules apply.
    let r = state.manager.handle_utterance("forget everything");
    ReplyDto { spoken: r.spoken, trace_id: r.trace_id }
}

#[tauri::command]
pub fn open_menu(app: AppHandle) {
    // Toggle the settings panel.
    if let Some(panel) = app.get_webview_window("panel") {
        let _ = panel.show();
        let _ = panel.set_focus();
    }
}

/// Register the global activation hotkey (Plan §2.1 secondary activation).
pub fn register_hotkey(app: &AppHandle, manager: Arc<JarvisManager>, hotkey: &str) {
    let shortcut: Shortcut = match hotkey.parse() {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("invalid hotkey '{hotkey}': {e}; falling back to Ctrl+Alt+Space");
            "Ctrl+Alt+Space".parse().expect("fallback hotkey parses")
        }
    };
    let gs = app.global_shortcut();
    let mgr = manager.clone();
    let app_handle = app.clone();
    if let Err(e) = gs.on_shortcut(shortcut, move |_app, _sc, event| {
        if event.state() == ShortcutState::Pressed {
            mgr.activate();
            if let Some(orb) = app_handle.get_webview_window("orb") {
                let _ = orb.show();
                let _ = orb.set_focus();
            }
            let _ = app_handle.emit("jarvis-say", "Listening, sir.");
        }
    }) {
        tracing::error!("failed to register hotkey: {e}");
    }
}
