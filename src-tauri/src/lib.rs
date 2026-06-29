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

    // Surface panics (e.g. in the voice/activation threads) through the log
    // pipeline instead of letting them vanish to stderr, then chain the default
    // hook so the backtrace still prints.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "unknown".into());
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "<non-string panic payload>".into());
        tracing::error!(panic.location = %location, panic.message = %msg, "thread panicked");
        default_hook(info);
    }));

    let settings = Settings::load();
    let memory_path = platform::data_dir().join("memory.db");
    std::fs::create_dir_all(platform::data_dir()).ok();

    // Surface macOS permission state at startup. Missing Screen Recording is the
    // #1 cause of "JARVIS makes up what's on my screen" — without it the OS hands
    // back a blank frame and the vision model hallucinates. Log it loudly so it's
    // obvious rather than silent.
    #[cfg(target_os = "macos")]
    {
        use jarvis_core::tools::vision::macos_perms;
        if !macos_perms::screen_recording_granted() {
            tracing::warn!(
                "Screen Recording permission NOT granted — screen vision will be \
                 disabled until you grant it (System Settings → Privacy & Security \
                 → Screen Recording) and restart. Launching from a terminal? Grant \
                 it to the terminal app."
            );
        } else {
            tracing::info!("Screen Recording permission: granted");
        }
        if !macos_perms::accessibility_granted() {
            tracing::warn!(
                "Accessibility permission NOT granted — triple-⌘ activation and \
                 'read selection' need it (System Settings → Privacy & Security → \
                 Accessibility)."
            );
        } else {
            tracing::info!("Accessibility permission: granted");
        }
    }

    // Pick a real local LLM (Ollama). If it's installed but not running, start
    // `ollama serve` automatically so JARVIS reasons without manual setup.
    let ollama = jarvis_core::llm::OllamaBackend::new();
    if !ollama.is_available() {
        ensure_ollama_running();
    }
    let ollama_up = ollama.is_available();
    let backend: Box<dyn jarvis_core::llm::LlmBackend> = if ollama_up {
        tracing::info!("using Ollama local LLM backend");
        Box::new(ollama)
    } else {
        tracing::info!("Ollama not detected; using offline stub backend");
        Box::new(jarvis_core::llm::StubBackend::default())
    };

    // Make the eyes work out of the box: pull the reasoning + vision models in
    // the background if they aren't present yet (first run downloads ~5GB once).
    if ollama_up {
        let vision_model =
            std::env::var("JARVIS_VISION_MODEL").unwrap_or_else(|_| "llava".into());
        ensure_models_in_background(vec!["llama3.2:3b".into(), vision_model]);
    }
    let manager = match JarvisManager::new_with_backend(
        settings.clone(),
        memory_path.to_str().unwrap_or(":memory:"),
        backend,
    ) {
        Ok(m) => m,
        Err(e) => {
            // Can't start the core (e.g. unwritable data dir / corrupt DB) —
            // fail with a clear message and a non-zero exit instead of a panic
            // backtrace the user can't act on.
            tracing::error!("failed to start JARVIS core: {e}");
            eprintln!(
                "JARVIS could not start: {e}\n\
                 Check that the data directory is writable: {}",
                memory_path.display()
            );
            std::process::exit(1);
        }
    };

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

            // Single-⌥: interrupt current listening and restart.
            let opt_voice = voice.clone();
            activation::spawn_option_key_listener(move || {
                opt_voice.interrupt_and_listen();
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

            // Apply the configured default watch mode on launch (off unless the
            // user persisted "proactive"/"narrate" in settings).
            match settings.vision.watch_mode.as_str() {
                "proactive" => manager.set_ambient_mode(jarvis_core::AmbientMode::Proactive),
                "narrate" => manager.set_ambient_mode(jarvis_core::AmbientMode::Narrate),
                _ => {}
            }

            // Ambient eye: peripheral-vision pass on the configured cadence
            // (self-gated by the privacy setting, battery, and the watch mode).
            // Native xcap capture takes ~5ms — no temp files, no CLI overhead.
            let eye_mgr = manager.clone();
            let poll = settings.vision.poll_interval_secs.max(1) as u64;
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(poll));
                eye_mgr.ambient_tick();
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
        .unwrap_or_else(|e| {
            tracing::error!("fatal error while running JARVIS: {e}");
            eprintln!("JARVIS exited with a fatal error: {e}");
            std::process::exit(1);
        });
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

/// Pull each model in the background if Ollama doesn't already have it, so the
/// reasoning + vision brains are ready without any manual `ollama pull`. Runs
/// off the launch thread (downloads are large and slow on first run).
fn ensure_models_in_background(models: Vec<String>) {
    use std::process::{Command, Stdio};
    std::thread::spawn(move || {
        let host = std::env::var("OLLAMA_HOST")
            .unwrap_or_else(|_| "http://127.0.0.1:11434".into());
        // What's already pulled?
        let installed = jarvis_core::observability::http_client()
            .get(format!("{host}/api/tags"))
            .send()
            .ok()
            .and_then(|r| r.json::<serde_json::Value>().ok())
            .map(|v| v["models"].to_string())
            .unwrap_or_default();
        for model in models {
            // Match on the bare name so "llava" satisfies "llava:latest" etc.
            let base = model.split(':').next().unwrap_or(&model);
            if installed.contains(base) {
                tracing::info!("model '{model}' already present");
                continue;
            }
            tracing::info!("pulling model '{model}' in the background…");
            let status = Command::new("ollama")
                .arg("pull")
                .arg(&model)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            match status {
                Ok(s) if s.success() => tracing::info!("model '{model}' ready"),
                _ => tracing::warn!("failed to pull model '{model}'"),
            }
        }
    });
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
