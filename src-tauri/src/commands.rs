//! Commands the UI calls. Errors are returned as plain sentences for the UI
//! to show as-is. Heavy work runs on the blocking pool; dialogs run in Rust
//! so the page needs no file-system permissions.

use std::path::{Path, PathBuf};
use std::sync::{Arc, MutexGuard};

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State, Theme, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use uncapture_core::document::{self, DocumentOptions, DocumentSummary};
use uncapture_core::mark::{self, Site, SiteFile, SiteSettings};
use uncapture_core::social::{self, SocialOptions};
use uncapture_core::{keys, reader, web, FontSet, Rng, Style, Template};

use crate::db::{Db, HistoryRow, NewHistory, Settings};
use crate::{AppState, FontState};

type CmdResult<T> = Result<T, String>;

fn db<'a>(state: &'a State<'_, AppState>) -> CmdResult<MutexGuard<'a, Db>> {
    state.db.lock().map_err(|_| "The database is unavailable. Restart UnCapture.".to_string())
}

fn sql(e: rusqlite::Error) -> String {
    format!("Couldn't save to the local database ({e}).")
}

fn fonts(state: &State<'_, AppState>) -> Arc<FontSet> {
    state.fonts.read().map(|f| f.set.clone()).unwrap_or_else(|p| p.into_inner().set.clone())
}

async fn blocking<T: Send + 'static>(job: impl FnOnce() -> CmdResult<T> + Send + 'static) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(job).await.map_err(|e| format!("The task failed ({e})."))?
}

fn title_of(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("Untitled");
    let mut title: String = line.chars().take(90).collect();
    if line.chars().count() > 90 {
        title.push('…');
    }
    title
}

fn main_window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}

// ---- bootstrap & settings ---------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyInfo {
    id: i64,
    label: String,
    masked: String,
    created_at: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FontInfo {
    label: String,
    custom: bool,
    error: Option<String>,
    glyphs: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    settings: Settings,
    keys: Vec<KeyInfo>,
    font: FontInfo,
    version: String,
    default_notice: String,
    default_reader_label: String,
    data_dir: String,
}

fn key_infos(db: &Db) -> CmdResult<Vec<KeyInfo>> {
    Ok(db
        .keys()
        .map_err(sql)?
        .into_iter()
        .map(|k| KeyInfo { id: k.id, masked: keys::mask(&k.code), label: k.label, created_at: k.created_at })
        .collect())
}

fn font_info(state: &State<'_, AppState>) -> FontInfo {
    let f = state.fonts.read().unwrap_or_else(|p| p.into_inner());
    FontInfo {
        label: f.set.label.clone(),
        custom: f.custom,
        error: f.error.clone(),
        glyphs: f.set.get(Style::Regular).glyph_count(),
    }
}

#[tauri::command]
pub fn bootstrap(app: AppHandle, state: State<'_, AppState>) -> CmdResult<Bootstrap> {
    let db = db(&state)?;
    Ok(Bootstrap {
        settings: db.settings(),
        keys: key_infos(&db)?,
        font: font_info(&state),
        version: app.package_info().version.to_string(),
        default_notice: web::DEFAULT_NOTICE.into(),
        default_reader_label: reader::DEFAULT_LABEL.into(),
        data_dir: app.path().app_data_dir().map(|p| p.display().to_string()).unwrap_or_default(),
    })
}

/// Settings the UI may write directly, with their validators.
fn valid_setting(key: &str, value: &str) -> bool {
    let bool_like = matches!(value, "0" | "1");
    match key {
        "last_view" => matches!(value, "social" | "web" | "document" | "site" | "history" | "keys" | "settings"),
        "web_style" => Style::parse(value).is_some(),
        "web_frames" => matches!(value, "0" | "2" | "3"),
        "text_size" => value.parse().is_ok_and(|n| crate::db::TEXT_SIZES.contains(&n)),
        "keep_history" | "notice_enabled" | "web_reader" | "social_lookalikes" | "social_joiners" | "social_reorder"
        | "document_decoys" | "document_shuffle" | "document_rights" => bool_like,
        "notice_text" => value.chars().count() <= 1000,
        "reader_label" => value.chars().count() <= crate::db::READER_LABEL_CHARS,
        "draft_social" | "draft_web" => value.chars().count() <= uncapture_core::MAX_INPUT_CHARS,
        _ => false,
    }
}

#[tauri::command]
pub fn set_setting(state: State<'_, AppState>, key: String, value: String) -> CmdResult<()> {
    if !valid_setting(&key, &value) {
        return Err(format!("Unknown or invalid setting: {key}"));
    }
    db(&state)?.set(&key, &value).map_err(sql)
}

#[tauri::command]
pub fn set_theme(window: WebviewWindow, state: State<'_, AppState>, theme: String) -> CmdResult<()> {
    let native = match theme.as_str() {
        "light" => Some(Theme::Light),
        "dark" => Some(Theme::Dark),
        "system" => None,
        _ => return Err("Unknown theme.".into()),
    };
    let db = db(&state)?;
    match native {
        Some(_) => db.set("theme", &theme).map_err(sql)?,
        None => db.remove("theme").map_err(sql)?,
    }
    let _ = window.set_theme(native);
    Ok(())
}

// ---- clipboard & files --------------------------------------------------------

#[tauri::command]
pub fn copy_text(text: String) -> CmdResult<()> {
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(text))
        .map_err(|e| format!("Couldn't copy to the clipboard ({e})."))
}

fn save_dialog(app: &AppHandle, title: &str, file_name: &str, filter: (&str, &[&str])) -> Option<PathBuf> {
    let mut dialog = app.dialog().file().set_title(title).set_file_name(file_name).add_filter(filter.0, filter.1);
    if let Some(window) = main_window(app) {
        dialog = dialog.set_parent(&window);
    }
    dialog.blocking_save_file().and_then(|p| p.into_path().ok())
}

/// Save text from the UI. Returns the path, or `None` if cancelled.
#[tauri::command]
pub async fn save_text(app: AppHandle, file_name: String, content: String) -> CmdResult<Option<String>> {
    // "Folder/name.ext" suggestions keep only the name; the dialog picks the folder.
    let file_name = Path::new(&file_name).file_name().and_then(|n| n.to_str()).unwrap_or("file.txt").to_string();
    let ext = Path::new(&file_name).extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    let (label, ext) = match ext.as_deref() {
        Some("html") => ("Web page", "html"),
        Some("css") => ("Stylesheet", "css"),
        Some("json") => ("JSON", "json"),
        Some("xml") => ("XML", "xml"),
        Some("js") => ("JavaScript", "js"),
        Some("txt") => ("Text", "txt"),
        // Names like "_headers" have no extension and must keep none.
        _ => ("All files", "*"),
    };
    blocking(move || {
        let Some(path) = save_dialog(&app, "Save", &file_name, (label, &[ext])) else { return Ok(None) };
        std::fs::write(&path, content).map_err(|e| format!("Couldn't save the file ({e})."))?;
        Ok(Some(path.display().to_string()))
    })
    .await
}

#[tauri::command]
pub async fn save_font(app: AppHandle, file_name: String, font_base64: String) -> CmdResult<Option<String>> {
    let bytes = BASE64.decode(font_base64).map_err(|_| "The font data is damaged.".to_string())?;
    blocking(move || {
        let Some(path) = save_dialog(&app, "Save font", &file_name, ("TrueType font", &["ttf"])) else { return Ok(None) };
        std::fs::write(&path, bytes).map_err(|e| format!("Couldn't save the font ({e})."))?;
        Ok(Some(path.display().to_string()))
    })
    .await
}

#[tauri::command]
pub fn open_path(app: AppHandle, path: String) -> CmdResult<()> {
    app.opener().open_path(path, None::<&str>).map_err(|e| format!("Couldn't open the file ({e})."))
}

#[tauri::command]
pub fn reveal_path(app: AppHandle, path: String) -> CmdResult<()> {
    app.opener().reveal_item_in_dir(path).map_err(|e| format!("Couldn't show the file ({e})."))
}

// ---- social ------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SocialView {
    text: String,
    scraped: String,
    characters: usize,
    scrambled: usize,
    history_id: Option<i64>,
}

#[tauri::command]
pub async fn obscure_social(state: State<'_, AppState>, text: String, options: SocialOptions) -> CmdResult<SocialView> {
    let input = text.clone();
    let result = blocking(move || social::obscure(&input, &options, &mut Rng::secure()).map_err(|e| e.to_string())).await?;
    let db = db(&state)?;
    let history_id = if db.settings().keep_history {
        Some(
            db.add_history(NewHistory {
                mode: "social",
                title: title_of(&text),
                input: &text,
                output: &result.text,
                family: None,
                style: None,
                font: None,
                key_label: None,
                stats: serde_json::json!({ "characters": result.characters, "scrambled": result.scrambled, "options": options }),
            })
            .map_err(sql)?,
        )
    } else {
        None
    };
    Ok(SocialView {
        text: result.text,
        scraped: result.scraped,
        characters: result.characters,
        scrambled: result.scrambled,
        history_id,
    })
}

// ---- web ---------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebView {
    family: String,
    style: Style,
    encoded: String,
    /// Time split frames, for the live preview (empty when off).
    frames: Vec<String>,
    font_base64: String,
    filename: String,
    css: String,
    embedded_css: String,
    html: String,
    document: String,
    substituted: usize,
    unsupported: usize,
    glyphs: usize,
    /// The text had been through Social post and was restored first.
    unscrambled: bool,
    key_label: Option<String>,
    scraped: String,
    codes: String,
    history_id: Option<i64>,
}

fn code_points(text: &str, limit: usize) -> String {
    let visible: Vec<char> = text.chars().filter(|&c| !social::is_invisible(c) && !c.is_whitespace()).collect();
    let mut out: Vec<String> = visible.iter().take(limit).map(|c| format!("U+{:04X}", *c as u32)).collect();
    if visible.len() > limit {
        out.push("…".into());
    }
    out.join(" ")
}

fn key_badge(db: &Db, id: i64) -> Option<String> {
    let code = db.key_code(id)?;
    let label = db.key_label(id).filter(|l| !l.trim().is_empty());
    Some(match label {
        Some(label) => format!("{label} ({})", keys::mask(&code)),
        None => keys::mask(&code),
    })
}

#[tauri::command]
pub async fn obscure_web(state: State<'_, AppState>, text: String, style: String) -> CmdResult<WebView> {
    let style = Style::parse(&style).ok_or("Unknown font style.")?;
    let (settings, key) = {
        let db = db(&state)?;
        let settings = db.settings();
        let key = if settings.keys_enabled { settings.selected_key.and_then(|id| db.key_code(id).map(|c| (id, c))) } else { None };
        (settings, key)
    };
    let set = fonts(&state);
    let notice = settings.notice_enabled.then(|| settings.notice_text.clone());
    let input = text.clone();
    let key_code = key.as_ref().map(|(_, c)| c.clone());
    let frames = settings.web_frames;
    let reader = settings.web_reader.then(|| settings.reader_label.clone());
    let result = blocking(move || {
        let template: &Template = set.get(style);
        let options = web::WebOptions { style, key: key_code.as_deref(), notice: notice.as_deref(), frames, reader: reader.as_deref() };
        web::obscure(&input, template, &options, &mut Rng::secure()).map_err(|e| e.to_string())
    })
    .await?;

    let db = db(&state)?;
    let key_label = key.and_then(|(id, _)| key_badge(&db, id));
    let history_id = if settings.keep_history {
        Some(
            db.add_history(NewHistory {
                mode: "web",
                title: title_of(&text),
                input: &text,
                output: &result.encoded,
                family: Some(&result.family),
                style: Some(style_name(style)),
                font: Some(&result.font),
                key_label: key_label.clone(),
                stats: serde_json::json!({
                    "substituted": result.coverage.substituted,
                    "unsupported": result.coverage.unsupported,
                    "glyphs": result.glyphs,
                    "frames": result.frames.len(),
                    "reader": settings.web_reader,
                }),
            })
            .map_err(sql)?,
        )
    } else {
        None
    };
    Ok(WebView {
        scraped: social::scraped_view(&result.encoded),
        codes: code_points(&result.encoded, 48),
        family: result.family,
        style: result.style,
        encoded: result.encoded,
        frames: result.frames,
        font_base64: result.font_base64,
        filename: result.filename,
        css: result.css,
        embedded_css: result.embedded_css,
        html: result.html,
        document: result.document,
        substituted: result.coverage.substituted,
        unsupported: result.coverage.unsupported,
        glyphs: result.glyphs,
        unscrambled: result.unscrambled,
        key_label,
        history_id,
    })
}

fn style_name(style: Style) -> &'static str {
    match style {
        Style::Regular => "regular",
        Style::Bold => "bold",
        Style::Italic => "italic",
        Style::BoldItalic => "bold-italic",
    }
}

// ---- documents ---------------------------------------------------------------

#[tauri::command]
pub async fn pick_document(app: AppHandle) -> CmdResult<Option<String>> {
    blocking(move || {
        let mut dialog = app
            .dialog()
            .file()
            .set_title("Choose a PDF or Word document")
            .add_filter("PDF or Word", &["pdf", "docx"]);
        if let Some(window) = main_window(&app) {
            dialog = dialog.set_parent(&window);
        }
        Ok(dialog.blocking_pick_file().and_then(|p| p.into_path().ok()).map(|p| p.display().to_string()))
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentView {
    source_name: String,
    output_path: Option<String>,
    summary: DocumentSummary,
    history_id: Option<i64>,
}

#[tauri::command]
pub async fn protect_document(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    options: DocumentOptions,
) -> CmdResult<DocumentView> {
    let source = PathBuf::from(&path);
    let source_name = source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone());
    let set = fonts(&state);
    let name = source_name.clone();
    let read_path = source.clone();
    let protected = blocking(move || {
        let meta = std::fs::metadata(&read_path).map_err(|e| format!("Couldn't open {name} ({e})."))?;
        if meta.len() as usize > uncapture_core::MAX_DOCUMENT_BYTES {
            return Err("That file is over 50 MB.".into());
        }
        let bytes = std::fs::read(&read_path).map_err(|e| format!("Couldn't read {name} ({e})."))?;
        document::protect(&bytes, &name, &set, &options, &mut Rng::secure()).map_err(|e| e.to_string())
    })
    .await?;

    let stem = source.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "document".into());
    let suggested = format!("{stem} (protected).pdf");
    // Rebuilt from components so it uses native separators: the Windows file
    // dialog ignores a starting folder written with forward slashes.
    let dir = source.parent().map(|p| p.components().collect::<PathBuf>());
    let pdf = protected.pdf;
    let output_path = blocking(move || {
        let mut dialog = app.dialog().file().set_title("Save protected PDF").set_file_name(&suggested).add_filter("PDF", &["pdf"]);
        if let Some(dir) = dir {
            dialog = dialog.set_directory(dir);
        }
        if let Some(window) = main_window(&app) {
            dialog = dialog.set_parent(&window);
        }
        let Some(out) = dialog.blocking_save_file().and_then(|p| p.into_path().ok()) else { return Ok(None) };
        std::fs::write(&out, &pdf).map_err(|e| format!("Couldn't save the PDF ({e})."))?;
        Ok(Some(out.display().to_string()))
    })
    .await?;

    let mut history_id = None;
    if let Some(out) = &output_path {
        let db = db(&state)?;
        if db.settings().keep_history {
            history_id = Some(
                db.add_history(NewHistory {
                    mode: "document",
                    title: source_name.clone(),
                    input: &path,
                    output: out,
                    family: None,
                    style: None,
                    font: None,
                    key_label: None,
                    stats: serde_json::to_value(&protected.summary).unwrap_or_default(),
                })
                .map_err(sql)?,
            );
        }
    }
    Ok(DocumentView { source_name, output_path, summary: protected.summary, history_id })
}

// ---- font keys -----------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeysView {
    keys: Vec<KeyInfo>,
    selected_key: Option<i64>,
    keys_enabled: bool,
}

fn keys_view(db: &Db) -> CmdResult<KeysView> {
    let s = db.settings();
    Ok(KeysView { keys: key_infos(db)?, selected_key: s.selected_key, keys_enabled: s.keys_enabled })
}

#[tauri::command]
pub fn create_key(state: State<'_, AppState>, label: String) -> CmdResult<KeysView> {
    let db = db(&state)?;
    let code = keys::generate(&mut Rng::secure());
    let id = db.add_key(&code, label.trim()).map_err(sql)?;
    db.set("selected_key", &id.to_string()).map_err(sql)?;
    db.set("keys_enabled", "1").map_err(sql)?;
    keys_view(&db)
}

#[tauri::command]
pub fn import_key(state: State<'_, AppState>, code: String, label: String) -> CmdResult<KeysView> {
    let code = keys::parse(&code).ok_or("That key isn't valid. Paste the whole key: 24 letters and numbers.")?;
    let db = db(&state)?;
    let id = db.add_key(&code, label.trim()).map_err(sql)?;
    db.set("selected_key", &id.to_string()).map_err(sql)?;
    db.set("keys_enabled", "1").map_err(sql)?;
    keys_view(&db)
}

#[tauri::command]
pub fn select_key(state: State<'_, AppState>, id: i64) -> CmdResult<KeysView> {
    let db = db(&state)?;
    db.key_code(id).ok_or("That key no longer exists.")?;
    db.set("selected_key", &id.to_string()).map_err(sql)?;
    keys_view(&db)
}

#[tauri::command]
pub fn set_keys_enabled(state: State<'_, AppState>, enabled: bool) -> CmdResult<KeysView> {
    let db = db(&state)?;
    if enabled && db.settings().selected_key.is_none() {
        let code = keys::generate(&mut Rng::secure());
        let id = db.add_key(&code, "").map_err(sql)?;
        db.set("selected_key", &id.to_string()).map_err(sql)?;
    }
    db.set("keys_enabled", if enabled { "1" } else { "0" }).map_err(sql)?;
    keys_view(&db)
}

#[tauri::command]
pub fn rename_key(state: State<'_, AppState>, id: i64, label: String) -> CmdResult<KeysView> {
    let label: String = label.trim().chars().take(60).collect();
    let db = db(&state)?;
    db.rename_key(id, &label).map_err(sql)?;
    keys_view(&db)
}

#[tauri::command]
pub fn delete_key(state: State<'_, AppState>, id: i64) -> CmdResult<KeysView> {
    let db = db(&state)?;
    db.delete_key(id).map_err(sql)?;
    if db.settings().selected_key.is_none() {
        db.remove("selected_key").map_err(sql)?;
        db.set("keys_enabled", "0").map_err(sql)?;
    }
    keys_view(&db)
}

/// Copies the full key straight to the clipboard, so it never sits in the page.
#[tauri::command]
pub fn copy_key(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let code = db(&state)?.key_code(id).ok_or("That key no longer exists.")?;
    copy_text(code)
}

// ---- history -------------------------------------------------------------------

#[tauri::command]
pub fn list_history(state: State<'_, AppState>, query: String, mode: Option<String>) -> CmdResult<Vec<HistoryRow>> {
    let mode = mode.filter(|m| matches!(m.as_str(), "social" | "web" | "document"));
    db(&state)?.list_history(query.trim(), mode.as_deref(), 300).map_err(sql)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryDetail {
    #[serde(flatten)]
    row: HistoryRow,
    input: String,
    output: String,
    /// Rebuilt web outputs, for web entries.
    web: Option<WebView>,
    exists: Option<bool>,
}

#[tauri::command]
pub fn get_history(state: State<'_, AppState>, id: i64) -> CmdResult<HistoryDetail> {
    let db = db(&state)?;
    let full = db.history(id).map_err(sql)?.ok_or("That history entry no longer exists.")?;
    let settings = db.settings();
    let web = match (&full.family, &full.font) {
        (Some(family), Some(font)) if full.row.mode == "web" => {
            let notice = settings.notice_enabled.then_some(settings.notice_text.as_str());
            let stat = |k: &str| full.row.stats.get(k).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            // Time split frames are rebuilt from the font; entries made without it get none.
            let count = u8::try_from(stat("frames")).unwrap_or(0);
            let frames = web::split_frames(&full.output, font, count).unwrap_or_default();
            let sealed = (full.row.stats.get("reader").and_then(|v| v.as_bool()) == Some(true))
                .then(|| reader::seal(&web::plain_text(&full.input).0, &settings.reader_label, &mut Rng::secure()));
            let out = web::outputs(family, &full.output, &frames, font, notice, sealed.as_ref());
            let style = full.style.as_deref().and_then(Style::parse).unwrap_or_default();
            Some(WebView {
                css: out.css,
                embedded_css: out.embedded_css,
                scraped: social::scraped_view(&full.output),
                codes: code_points(&full.output, 48),
                family: family.clone(),
                style,
                encoded: full.output.clone(),
                frames,
                font_base64: out.font_base64,
                filename: out.filename,
                html: out.html,
                document: out.document,
                substituted: stat("substituted"),
                unsupported: stat("unsupported"),
                glyphs: stat("glyphs"),
                unscrambled: false,
                key_label: full.row.key_label.clone(),
                history_id: Some(full.row.id),
            })
        }
        _ => None,
    };
    let exists = (full.row.mode == "document").then(|| Path::new(&full.output).exists());
    Ok(HistoryDetail { row: full.row, input: full.input, output: full.output, web, exists })
}

#[tauri::command]
pub fn delete_history(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    db(&state)?.delete_history(id).map_err(sql)
}

#[tauri::command]
pub fn clear_history(state: State<'_, AppState>) -> CmdResult<usize> {
    db(&state)?.clear_history().map_err(sql)
}

// ---- your site (Mark + Gate) -------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteView {
    origin: String,
    settings: SiteSettings,
    files: Vec<SiteFile>,
    checks: String,
}

/// The gate secret: made once in Rust, kept in the local database, never typed by the UI.
fn gate_secret(db: &Db, rotate: bool) -> CmdResult<String> {
    if !rotate {
        if let Some(secret) = db.get("gate_secret").filter(|s| s.len() >= 32) {
            return Ok(secret);
        }
    }
    let secret = mark::new_secret(&mut Rng::secure());
    db.set("gate_secret", &secret).map_err(sql)?;
    Ok(secret)
}

/// Validate the site settings, save them, and build the Mark files and the Gate worker.
#[tauri::command]
pub fn make_site_files(state: State<'_, AppState>, settings: SiteSettings, rotate_secret: Option<bool>) -> CmdResult<SiteView> {
    let site = Site::new(&settings).map_err(|e| e.to_string())?;
    let db = db(&state)?;
    let secret = gate_secret(&db, rotate_secret.unwrap_or(false))?;
    let saved = serde_json::to_string(&site.settings).map_err(|e| e.to_string())?;
    db.set("site_setup", &saved).map_err(sql)?;
    let files = site.files(&secret).map_err(|e| e.to_string())?;
    Ok(SiteView { origin: site.origin.clone(), checks: site.checks(), settings: site.settings, files })
}

// ---- template font ---------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TemplateChoice {
    Bundled,
    Pick,
}

#[tauri::command]
pub async fn set_template_font(app: AppHandle, state: State<'_, AppState>, choice: TemplateChoice) -> CmdResult<FontInfo> {
    match choice {
        TemplateChoice::Bundled => {
            let set = FontSet::bundled().map_err(|e| e.to_string())?;
            db(&state)?.remove("template_path").map_err(sql)?;
            *state.fonts.write().unwrap_or_else(|p| p.into_inner()) = FontState { set: Arc::new(set), custom: false, error: None };
        }
        TemplateChoice::Pick => {
            let picked = blocking(move || {
                let mut dialog = app
                    .dialog()
                    .file()
                    .set_title("Choose a template font")
                    .add_filter("Fonts", &["ttf", "otf"]);
                if let Some(window) = main_window(&app) {
                    dialog = dialog.set_parent(&window);
                }
                let Some(path) = dialog.blocking_pick_file().and_then(|p| p.into_path().ok()) else { return Ok(None) };
                let bytes = std::fs::read(&path).map_err(|e| format!("Couldn't read the font ({e})."))?;
                let template = Template::parse(&bytes).map_err(|e| e.to_string())?;
                Ok(Some((path, template)))
            })
            .await?;
            let Some((path, template)) = picked else { return Ok(font_info(&state)) };
            db(&state)?.set("template_path", &path.display().to_string()).map_err(sql)?;
            *state.fonts.write().unwrap_or_else(|p| p.into_inner()) =
                FontState { set: Arc::new(FontSet::single(template)), custom: true, error: None };
        }
    }
    Ok(font_info(&state))
}
