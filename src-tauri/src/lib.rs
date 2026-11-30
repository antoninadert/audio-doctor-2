pub mod analyze;
pub mod audio;
pub mod bundled;
pub mod engine;
pub mod env;
pub mod installer;
pub mod mux;
pub mod probe;

pub use engine::{enhance, render_headless};

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub struct AppState {
    /// Arc pour que le thread de rendu puisse lire le drapeau d'annulation.
    pub cancelled: Arc<AtomicBool>,
    pub setup_cancelled: AtomicBool,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            cancelled: Arc::new(AtomicBool::new(false)),
            setup_cancelled: AtomicBool::new(false),
        })
        .invoke_handler(tauri::generate_handler![
            env::check_env,
            engine::enhance,
            engine::cancel_enhance,
            installer::run_setup,
            installer::cancel_setup,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
