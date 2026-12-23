mod updater;
mod window_layout;

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{
    image::Image,
    menu::{CheckMenuItem, Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    App, AppHandle, Emitter, Manager, RunEvent, WindowEvent,
};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

const MAIN_WINDOW: &str = "main";

#[derive(Default)]
struct PendingOpen(AtomicBool);

// Kept on top between copies. Never outlives the editor being visible.
#[derive(Default)]
struct Resident(AtomicBool);

struct ShortcutUnavailable(bool);

#[tauri::command]
fn shortcut_unavailable(state: tauri::State<'_, ShortcutUnavailable>) -> bool {
    state.0
}

#[tauri::command]
fn set_resident(app: AppHandle, resident: bool) -> tauri::Result<bool> {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return Ok(false);
    };
    window.set_always_on_top(resident)?;
    app.state::<Resident>().0.store(resident, Ordering::Relaxed);
    Ok(resident)
}

#[tauri::command]
fn hide_editor(app: AppHandle) -> tauri::Result<()> {
    dismiss_editor(&app)
}

fn is_resident(app: &AppHandle) -> bool {
    app.state::<Resident>().0.load(Ordering::Relaxed)
}

// Hiding the editor always ends resident mode.
fn dismiss_editor(app: &AppHandle) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return Ok(());
    };
    if app.state::<Resident>().0.swap(false, Ordering::Relaxed) {
        if let Err(error) = window.set_always_on_top(false) {
            eprintln!("FlashPad window: {error}");
        }
        let _ = window.emit("resident-changed", false);
    }
    window_layout::save(app);
    window.hide()
}

fn show_editor(app: &AppHandle, toggle: bool, notify_editor: bool) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return Ok(());
    };

    if window.is_visible()? && !window.is_minimized()? {
        if toggle {
            // Resident while the user is in another app: the shortcut returns
            // to the editor instead of dismissing it.
            if is_resident(app) && !window.is_focused()? {
                window.set_focus()?;
                return window.emit("editor-opened", ());
            }
            return dismiss_editor(app);
        }
    } else {
        if window.is_minimized()? {
            window.unminimize()?;
        }
        if let Err(error) = window_layout::restore(&window) {
            eprintln!("FlashPad window layout: {error}");
        }
        window.show()?;
    }
    window.set_focus()?;
    if notify_editor {
        window.emit("editor-opened", ())?;
    }
    Ok(())
}

fn request_editor_update(app: &AppHandle) {
    let handle = app.clone();
    if let Err(error) = app.run_on_main_thread(move || {
        if let Err(error) = show_editor(&handle, false, false)
            .and_then(|()| handle.emit_to(MAIN_WINDOW, "update-panel-requested", ()))
        {
            eprintln!("FlashPad window: {error}");
        }
    }) {
        eprintln!("FlashPad window: {error}");
    }
}

fn request_editor(app: &AppHandle, toggle: bool) {
    let handle = app.clone();
    if let Err(error) = app.run_on_main_thread(move || {
        // The single-instance listener can receive a launch before setup completes.
        if handle.try_state::<ShortcutUnavailable>().is_none() {
            handle
                .state::<PendingOpen>()
                .0
                .store(true, Ordering::Relaxed);
            return;
        }
        if let Err(error) = show_editor(&handle, toggle, true) {
            eprintln!("FlashPad window: {error}");
        }
    }) {
        eprintln!("FlashPad window: {error}");
    }
}

fn setup_tray(app: &App) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "打开瞬笺", true, None::<&str>)?;
    let startup_status = app.autolaunch().is_enabled();
    if let Err(error) = &startup_status {
        eprintln!("FlashPad autostart: {error}");
    }
    let startup = CheckMenuItem::with_id(
        app,
        "autostart",
        "开机自启",
        true,
        startup_status.unwrap_or(false),
        None::<&str>,
    )?;
    let update = MenuItem::with_id(app, "updates", "检查更新…", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &startup, &update, &quit])?;
    updater::setup(app.handle(), update);

    #[cfg(target_os = "macos")]
    let icon = include_bytes!("../icons/tray-template.png");
    #[cfg(not(target_os = "macos"))]
    let icon = include_bytes!("../icons/32x32.png");

    TrayIconBuilder::with_id("flashpad")
        .icon(Image::from_bytes(icon)?)
        .icon_as_template(cfg!(target_os = "macos"))
        .tooltip("FlashPad · 瞬笺")
        .menu(&menu)
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "open" => request_editor(app, false),
            "autostart" => {
                let autolaunch = app.autolaunch();
                let result = autolaunch.is_enabled().and_then(|enabled| {
                    if enabled {
                        autolaunch.disable()
                    } else {
                        autolaunch.enable()
                    }
                });
                if let Err(error) = result {
                    eprintln!("FlashPad autostart: {error}");
                    request_editor(app, false);
                    let _ = app.emit_to(MAIN_WINDOW, "desktop-notice", "无法更新开机自启设置");
                }
                if let Ok(enabled) = autolaunch.is_enabled() {
                    let _ = startup.set_checked(enabled);
                }
            }
            "updates" => updater::tray_action(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if cfg!(target_os = "windows")
                && matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    }
                )
            {
                request_editor(tray.app_handle(), false);
            }
        })
        .build(app)?;
    Ok(())
}

pub fn run() {
    let shortcut = Shortcut::new(Some(Modifiers::ALT), Code::Space);
    let shortcut_id = shortcut.id();

    tauri::Builder::default()
        .manage(PendingOpen::default())
        .manage(Resident::default())
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            request_editor(app, false);
        }))
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(updater::plugin())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if shortcut.id() == shortcut_id && event.state() == ShortcutState::Pressed {
                        request_editor(app, true);
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            shortcut_unavailable,
            set_resident,
            hide_editor,
            window_layout::window_presets,
            window_layout::save_window_preset,
            window_layout::apply_window_preset,
            window_layout::window_resize_bounds,
            window_layout::set_window_resize_bounds,
            updater::update_status,
            updater::take_update_panel_request,
            updater::check_for_update,
            updater::download_update,
            updater::install_update,
            updater::open_update_release
        ])
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            window_layout::setup(app)?;
            setup_tray(app)?;
            let unavailable = app
                .global_shortcut()
                .register(shortcut)
                .is_err_and(|error| {
                    eprintln!("FlashPad Alt+Space: {error}");
                    true
                });
            app.manage(ShortcutUnavailable(unavailable));
            if app.state::<PendingOpen>().0.swap(false, Ordering::Relaxed) {
                request_editor(app.handle(), false);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != MAIN_WINDOW {
                return;
            }
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    if let Err(error) = dismiss_editor(window.app_handle()) {
                        eprintln!("FlashPad window: {error}");
                    }
                }
                WindowEvent::Moved(position) => {
                    window_layout::geometry_changed(window, None, Some(*position))
                }
                WindowEvent::Resized(size) => {
                    window_layout::geometry_changed(window, Some(*size), None)
                }
                WindowEvent::ScaleFactorChanged { new_inner_size, .. } => {
                    window_layout::geometry_changed(window, Some(*new_inner_size), None);
                }
                _ => {}
            }
        })
        .build(tauri::generate_context!())
        .expect("failed to build FlashPad")
        .run(|app, event| match event {
            RunEvent::ExitRequested { .. } => window_layout::save(app),
            RunEvent::Exit => window_layout::flush(app),
            _ => {}
        });
}
