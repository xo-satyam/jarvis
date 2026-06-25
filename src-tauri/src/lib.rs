//! Tauri shell — the thin adapter around `jarvis-core`.
//!
//! Owns the window/tray/global-shortcut and bridges the core's orb-state
//! changes to the webview via Tauri events. All logic lives in `jarvis-core`.

use std::sync::Arc;

use jarvis_core::{platform, JarvisManager, Settings};
use tauri::Emitter;

mod activation;
mod commands;
mod tray;
mod voice;

use voice::VoiceEngine;

/// Shared app state handed to every command.
pub struct AppState {
    pub manager: Arc<JarvisManager>,
    pub voice: Arc<VoiceEngine>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();

    let settings = Settings::load();
    let memory_path = platform::data_dir().join("memory.db");
    std::fs::create_dir_all(platform::data_dir()).ok();

    // Pick a real local LLM (Ollama). If it's installed but not running, start
    // `ollama serve` automatically so JARVIS reasons without manual setup.
    let ollama = jarvis_core::llm::OllamaBackend::new();
    if !ollama.is_available() {
        ensure_ollama_running();
    }
    let backend: Box<dyn jarvis_core::llm::LlmBackend> = if ollama.is_available() {
        tracing::info!("using Ollama local LLM backend");
        Box::new(ollama)
    } else {
        tracing::info!("Ollama not detected; using offline stub backend");
        Box::new(jarvis_core::llm::StubBackend::default())
    };
    let manager = JarvisManager::new_with_backend(
        settings.clone(),
        memory_path.to_str().unwrap_or(":memory:"),
        backend,
    )
    .expect("failed to start JARVIS core");

    // Speak replies aloud through the OS system voice (Piper when enabled).
    manager.set_tts_backend(Box::new(jarvis_core::audio::SystemTtsBackend::new(
        platform::current(),
    )));

    // Start the local observability dashboard (loopback only).
    jarvis_core::observability::dashboard::serve(settings.advanced.dashboard_port).ok();

    tauri::Builder::default()
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(move |app| {
            use tauri::Manager as _;
            let handle = app.handle().clone();

            // Wire core orb-state changes → webview events (tiny payloads).
            let emit_handle = handle.clone();
            manager.set_state_sink(Arc::new(move |state| {
                let _ = emit_handle.emit("orb-state", state);
            }));

            // The voice engine drives every activation (triple-⌘, hotkey, tray).
            let voice = VoiceEngine::new(manager.clone(), handle.clone());
            app.manage(AppState { manager: manager.clone(), voice: voice.clone() });

            // Triple-⌘ (macOS) / triple-Ctrl listen-only tap.
            let tap_voice = voice.clone();
            activation::spawn_triple_press(settings.activation.triple_press_window_ms, move || {
                tap_voice.trigger();
            });

            // Global hotkey + tray icon, both routed to the voice engine.
            tray::setup_tray(app)?;
            commands::register_hotkey(&handle, voice.clone(), &settings.activation.hotkey);

            // Make the orb visible on launch and park it top-right (the orb is
            // the primary UI; the settings panel is reachable from the tray /
            // right-clicking the orb).
            if let Some(orb) = app.get_webview_window("orb") {
                position_orb_top_right(&orb);
                let _ = orb.show();
            }
            manager.wake();

            // Greet so the user knows it's live and how to talk to it.
            manager.speak("JARVIS online. Triple-tap Command to talk to me, sir.");

            // Periodic tick: idle model unload + metric refresh.
            let tick_mgr = manager.clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(30));
                tick_mgr.tick();
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::handle_utterance,
            commands::confirm,
            commands::get_state,
            commands::get_settings,
            commands::save_settings,
            commands::forget_all,
            commands::open_menu,
            commands::activate,
        ])
        .run(tauri::generate_context!())
        .expect("error while running JARVIS");
}

/// If the `ollama` binary is installed but the server isn't up, launch
/// `ollama serve` in the background and wait briefly for it to come online.
fn ensure_ollama_running() {
    use std::process::{Command, Stdio};
    // Is the binary installed?
    if Command::new("ollama").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_err() {
        tracing::info!("ollama not installed; skipping auto-start");
        return;
    }
    tracing::info!("starting `ollama serve` in the background");
    let _ = Command::new("ollama")
        .arg("serve")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    // Wait up to ~5s for the server to accept connections.
    let probe = jarvis_core::llm::OllamaBackend::new();
    for _ in 0..10 {
        std::thread::sleep(std::time::Duration::from_millis(500));
        if probe.is_available() {
            tracing::info!("ollama is now running");
            return;
        }
    }
    tracing::warn!("ollama did not come online in time; using stub for now");
}

/// Park the orb in the top-right corner of the primary monitor (Plan §10.1).
fn position_orb_top_right(orb: &tauri::WebviewWindow) {
    use tauri::{LogicalPosition, PhysicalSize};
    if let Ok(Some(monitor)) = orb.primary_monitor() {
        let scale = monitor.scale_factor();
        let screen: PhysicalSize<u32> = *monitor.size();
        let win = orb.outer_size().unwrap_or(PhysicalSize::new(96, 96));
        let margin = 24.0;
        let x = (screen.width as f64 / scale) - (win.width as f64 / scale) - margin;
        let y = margin + 8.0;
        let _ = orb.set_position(LogicalPosition::new(x, y));
    }
}
