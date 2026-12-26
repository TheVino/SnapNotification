#![allow(dead_code)] // removed once every task is wired up

mod action;
mod audio;
mod flyout;
mod keys;
mod labels;
mod media;
mod settings;
mod theme;

use labels::label;
use tauri::{
    Manager,
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};
use windows::Win32::System::Threading::*;

pub fn run() {
    let _ = unsafe { SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS) };
    tauri::Builder::default()
        .setup(|app| {
            let settings = settings::load(&app.path().app_config_dir()?.join("settings.json"));
            let lang = settings.lang;
            flyout::start(settings);
            keys::start(action::start());

            let menu = Menu::new(app)?;
            #[cfg(debug_assertions)]
            menu.append(&MenuItem::with_id(app, "drop", "Debug: drop hook", true, None::<&str>)?)?;
            menu.append(&MenuItem::with_id(app, "quit", label(lang, "quit"), true, None::<&str>)?)?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().expect("bundled icon").clone())
                .tooltip("SnapNotification")
                .menu(&menu)
                .build(app)?;
            app.on_menu_event(|app, event| match event.id().as_ref() {
                #[cfg(debug_assertions)]
                "drop" => keys::drop_hook(),
                "quit" => app.exit(0),
                _ => {}
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("cannot start")
        .run(|_, event| {
            // Closing the settings window must not quit. app.exit(0) carries a code.
            if let tauri::RunEvent::ExitRequested { api, code: None, .. } = event {
                api.prevent_exit();
            }
        });
}
