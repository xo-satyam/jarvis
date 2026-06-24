//! System tray icon + menu (Plan §10.3, cross-platform via Tauri).

use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    App, Manager,
};

pub fn setup_tray(app: &App) -> tauri::Result<()> {
    let listen = MenuItem::with_id(app, "listen", "Listen", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
    let dashboard = MenuItem::with_id(app, "dashboard", "Dashboard", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit JARVIS", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&listen, &settings, &dashboard, &quit])?;

    let _tray = TrayIconBuilder::with_id("jarvis-tray")
        .tooltip("J.A.R.V.I.S.")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "listen" => {
                if let Some(state) = app.try_state::<crate::AppState>() {
                    state.manager.activate();
                }
                if let Some(orb) = app.get_webview_window("orb") {
                    let _ = orb.show();
                }
            }
            "settings" => {
                if let Some(panel) = app.get_webview_window("panel") {
                    let _ = panel.show();
                    let _ = panel.set_focus();
                }
            }
            "dashboard" => {
                let port = app
                    .try_state::<crate::AppState>()
                    .map(|s| s.manager.settings.read().advanced.dashboard_port)
                    .unwrap_or(54321);
                let _ = jarvis_core::platform::current_open_url(&format!("http://127.0.0.1:{port}"));
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok(())
}
