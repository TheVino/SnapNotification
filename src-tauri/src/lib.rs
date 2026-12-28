mod action;
mod audio;
mod canvas;
mod flyout;
mod keys;
mod labels;
mod media;
mod mixer;
mod settings;
mod taskbar;
mod theme;
#[cfg(feature = "latency-log")]
mod trace;

use auto_launch::{AutoLaunch, AutoLaunchBuilder, WindowsEnableMode};
use labels::label;
use serde::Serialize;
use settings::Settings;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Mutex, MutexGuard};
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent,
    Wry,
    menu::{CheckMenuItem, Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    webview::PageLoadEvent,
};
use windows::Win32::{
    System::Threading::*,
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
};
use windows::core::w;

struct App {
    file: PathBuf,
    settings: Mutex<Settings>,
    autostart: AutoLaunch,
    open: MenuItem<Wry>,
    pause: CheckMenuItem<Wry>,
    quit: MenuItem<Wry>,
}

impl App {
    fn settings(&self) -> MutexGuard<'_, Settings> {
        self.settings.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// What the settings page shows.
#[derive(Clone, Serialize)]
struct PageState {
    settings: Settings,
    autostart: bool,
    paused: bool,
    version: &'static str,
    themes: &'static [theme::ThemeColors],
    taskbar: Option<taskbar::Status>,
}

#[tauri::command]
fn get_state(state: State<App>) -> PageState {
    PageState {
        settings: state.settings().clone(),
        autostart: state.autostart.is_enabled().unwrap_or(false),
        paused: keys::paused(),
        version: env!("CARGO_PKG_VERSION"),
        themes: theme::THEMES,
        taskbar: taskbar::status(),
    }
}

/// The settings changed outside the page (tray, dragging), or not the way it asked.
fn tell_page(app: &AppHandle) {
    let _ = app.emit("state-changed", get_state(app.state()));
}

/// Applies at once. `save` is false while a slider is still moving. An error means not saved.
#[tauri::command]
fn set_settings(state: State<App>, settings: Settings, save: bool) -> Result<(), String> {
    let mut current = state.settings();
    let new = current.replaced_by(settings);
    if new.lang != current.lang {
        let _ = state.open.set_text(label(new.lang, "settings"));
        let _ = state.pause.set_text(label(new.lang, "pause"));
        let _ = state.quit.set_text(label(new.lang, "quit"));
    }
    *current = new.clone();
    flyout::apply(new.clone());
    taskbar::apply(&new);
    if save { settings::save(&state.file, &new).map_err(|e| e.to_string()) } else { Ok(()) }
}

#[tauri::command]
fn reset_positions(state: State<App>) -> Result<(), String> {
    let mut current = state.settings();
    current.positions.clear();
    flyout::apply(current.clone());
    settings::save(&state.file, &current).map_err(|e| e.to_string())
}

/// Windows lets only the user turn its Widgets button off, so this opens the place to do it.
#[tauri::command]
fn open_taskbar_settings() {
    let page = w!("ms-settings:taskbar");
    unsafe { ShellExecuteW(None, w!("open"), page, None, None, SW_SHOWNORMAL) };
}

/// A fixed address: nothing from the network decides what opens.
#[tauri::command]
fn open_download() {
    let page = w!("https://github.com/TheVino/SnapNotification/releases/latest");
    unsafe { ShellExecuteW(None, w!("open"), page, None, None, SW_SHOWNORMAL) };
}

#[tauri::command]
fn set_autostart(app: AppHandle, on: bool) {
    let auto = &app.state::<App>().autostart;
    let _ = if on { auto.enable() } else { auto.disable() };
    tell_page(&app); // with the real state, in case Windows refused
}

#[tauri::command]
fn set_paused(app: AppHandle, on: bool) {
    keys::set_paused(on);
    let _ = app.state::<App>().pause.set_checked(on);
    tell_page(&app);
}

/// The web view exists only while this window is open.
/// Runs off the main thread: creating a window inside a menu handler can deadlock.
fn open_settings(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Some(w) = app.get_webview_window("settings") {
            let _ = w.unminimize();
            let _ = w.set_focus();
            return;
        }
        let built =
            WebviewWindowBuilder::new(&app, "settings", WebviewUrl::App("settings.html".into()))
                .title("SnapNotification")
                .inner_size(520.0, 760.0)
                .min_inner_size(380.0, 400.0)
                // In the corner: the flyout, usually bottom center, is the preview and must not
                // cover it. Shrinks on small screens, so the title bar is always reachable.
                .position(24.0, 24.0)
                .prevent_overflow_with_margin(LogicalSize::new(48.0, 48.0))
                .visible(false) // until drawn, or it flashes white
                .on_page_load(|w, load| {
                    if load.event() == PageLoadEvent::Finished {
                        let _ = w.show();
                        let _ = w.set_focus();
                        flyout::set_preview(true);
                    }
                })
                .build();
        if let Ok(w) = built {
            let minimized = AtomicBool::new(false);
            w.on_window_event(move |event| match event {
                WindowEvent::Destroyed => flyout::set_preview(false),
                // Windows reports a minimized window as an empty one.
                WindowEvent::Resized(size) => {
                    let now = size.width == 0;
                    if minimized.swap(now, SeqCst) != now {
                        flyout::set_preview(!now);
                    }
                }
                _ => {}
            });
        }
    });
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let file = app.path().app_config_dir()?.join("settings.json");
    let settings = settings::load(&file);
    let lang = settings.lang;
    let open = MenuItem::with_id(app, "settings", label(lang, "settings"), true, None::<&str>)?;
    let pause =
        CheckMenuItem::with_id(app, "pause", label(lang, "pause"), true, false, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", label(lang, "quit"), true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &pause, &quit])?;
    #[cfg(any(debug_assertions, feature = "latency-log"))]
    menu.append(&MenuItem::with_id(app, "drop", "Debug: drop hook", true, None::<&str>)?)?;
    let autostart = AutoLaunchBuilder::new()
        .set_app_name(&app.package_info().name)
        .set_app_path(&std::env::current_exe()?.to_string_lossy())
        // Never for the whole PC, not even as administrator: the uninstaller could not undo it.
        .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
        .build()?;
    app.manage(App { file, settings: Mutex::new(settings), autostart, open, pause, quit });

    let handle = app.handle().clone();
    let moved = move |monitor, place| {
        let state = handle.state::<App>();
        let saved = {
            let mut current = state.settings();
            current.positions.insert(monitor, place);
            current.clone()
        };
        let _ = settings::save(&state.file, &saved); // still in place until the app closes
    };
    flyout::start(app.state::<App>().settings().clone(), Box::new(moved));
    let handle = app.handle().clone();
    taskbar::on_status(Box::new(move || tell_page(&handle)));
    keys::start(action::start());
    taskbar::apply(&app.state::<App>().settings());

    TrayIconBuilder::new()
        .icon(app.default_window_icon().expect("bundled icon").clone())
        .tooltip("SnapNotification")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                open_settings(tray.app_handle());
            }
        })
        .build(app)?;
    app.on_menu_event(|app, event| match event.id().as_ref() {
        "settings" => open_settings(app),
        "pause" => set_paused(app.clone(), !keys::paused()),
        #[cfg(any(debug_assertions, feature = "latency-log"))]
        "drop" => keys::drop_hook(),
        "quit" => app.exit(0),
        _ => {}
    });
    #[cfg(debug_assertions)]
    if std::env::args().any(|a| a == "--settings") {
        open_settings(app.handle());
    }
    Ok(())
}

pub fn run() {
    let _ = unsafe { SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS) };
    tauri::Builder::default()
        // Must be the first plugin.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| open_settings(app)))
        .invoke_handler(tauri::generate_handler![
            get_state,
            set_settings,
            reset_positions,
            open_taskbar_settings,
            open_download,
            set_autostart,
            set_paused
        ])
        .setup(setup)
        .build(tauri::generate_context!())
        .expect("cannot start")
        .run(|_, event| {
            // Closing the settings window must not quit. app.exit(0) carries a code.
            if let tauri::RunEvent::ExitRequested { api, code: None, .. } = event {
                api.prevent_exit();
            }
        });
}
