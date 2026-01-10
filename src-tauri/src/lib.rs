//! UnCapture desktop app: a Tauri shell around `uncapture-core`, with a local
//! SQLite store for settings, font keys and history.

mod commands;
mod db;

use std::sync::{Arc, Mutex, RwLock};

use tauri::{DragDropEvent, Emitter, Manager, Theme, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use uncapture_core::{FontSet, Template};

use crate::db::Db;

pub struct FontState {
    pub set: Arc<FontSet>,
    pub custom: bool,
    /// Why a saved custom template couldn't be loaded, if it couldn't.
    pub error: Option<String>,
}

pub struct AppState {
    pub db: Mutex<Db>,
    pub fonts: RwLock<FontState>,
}

fn load_fonts(template_path: Option<&str>) -> Result<FontState, Box<dyn std::error::Error>> {
    if let Some(path) = template_path {
        match std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| Template::parse(&b).map_err(|e| e.to_string())) {
            Ok(template) => return Ok(FontState { set: Arc::new(FontSet::single(template)), custom: true, error: None }),
            Err(e) => {
                return Ok(FontState {
                    set: Arc::new(FontSet::bundled()?),
                    custom: false,
                    error: Some(format!("Your template font at {path} couldn't be loaded ({e}), so the bundled font is in use.")),
                })
            }
        }
    }
    Ok(FontState { set: Arc::new(FontSet::bundled()?), custom: false, error: None })
}

#[derive(Clone, serde::Serialize)]
struct DragPayload {
    kind: &'static str,
    paths: Vec<String>,
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let db = Db::open(&dir.join("uncapture.db"))?;
            let settings = db.settings();
            let fonts = load_fonts(settings.template_path.as_deref())?;
            app.manage(AppState { db: Mutex::new(db), fonts: RwLock::new(fonts) });

            // Apply the saved theme and text size before first paint so nothing jumps.
            // The script can run before the page has a root element, so it waits for one.
            let (native, theme) = match settings.theme.as_str() {
                "light" => (Some(Theme::Light), "'light'"),
                "dark" => (Some(Theme::Dark), "'dark'"),
                _ => (None, "matchMedia('(prefers-color-scheme: dark)').matches?'dark':'light'"),
            };
            let scale = f64::from(settings.text_size) / 100.0;
            let script = format!(
                "(function(){{function a(){{var d=document.documentElement;if(!d)return false;\
                 d.dataset.theme={theme};d.style.setProperty('--text-scale','{scale}');return true}}\
                 if(!a())new MutationObserver(function(_,o){{if(a())o.disconnect()}}).observe(document,{{childList:true}})}})();"
            );
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("UnCapture")
                .inner_size(1180.0, 800.0)
                .min_inner_size(900.0, 640.0)
                .center()
                .theme(native)
                .initialization_script(&script)
                .build()?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::DragDrop(drag) = event {
                let payload = match drag {
                    DragDropEvent::Enter { paths, .. } => DragPayload { kind: "enter", paths: to_strings(paths) },
                    DragDropEvent::Drop { paths, .. } => DragPayload { kind: "drop", paths: to_strings(paths) },
                    DragDropEvent::Leave => DragPayload { kind: "leave", paths: Vec::new() },
                    _ => return,
                };
                let _ = window.emit("file-drag", payload);
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::set_setting,
            commands::set_theme,
            commands::copy_text,
            commands::save_text,
            commands::save_font,
            commands::open_path,
            commands::reveal_path,
            commands::obscure_social,
            commands::obscure_web,
            commands::pick_document,
            commands::protect_document,
            commands::make_site_files,
            commands::create_key,
            commands::import_key,
            commands::select_key,
            commands::set_keys_enabled,
            commands::rename_key,
            commands::delete_key,
            commands::copy_key,
            commands::list_history,
            commands::get_history,
            commands::delete_history,
            commands::clear_history,
            commands::set_template_font,
        ])
        .run(tauri::generate_context!())
        .expect("error while running UnCapture");
}

fn to_strings(paths: &[std::path::PathBuf]) -> Vec<String> {
    paths.iter().map(|p| p.display().to_string()).collect()
}
