#[allow(dead_code)]
mod keys;
#[allow(dead_code)] // wired up task by task
mod settings;

pub fn run() {
    tauri::Builder::default().build(tauri::generate_context!()).expect("cannot start").run(
        |_, event| {
            // Closing the settings window must not quit. app.exit(0) carries a code.
            if let tauri::RunEvent::ExitRequested { api, code: None, .. } = event {
                api.prevent_exit();
            }
        },
    );
}
