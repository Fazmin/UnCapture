//! UnCapture's engine for the browser demo. It mirrors the desktop app's
//! commands (src-tauri/src/commands.rs) without the database or the file
//! dialogs: the page keeps settings, keys and history in local storage and
//! calls these functions for everything the engine does. Results are JSON in
//! the same shape the desktop commands return, so ui/app.js runs unchanged.
//!
//! WebAssembly can't unwind, so a panic (a malformed PDF, say) stops this
//! instance. The page runs it in a worker and starts a fresh one when that happens.

use std::cell::RefCell;
use std::rc::Rc;

use serde::Serialize;
use uncapture_core::document::{self, DocumentOptions, DocumentSummary};
use uncapture_core::mark::{self, Site, SiteFile, SiteSettings};
use uncapture_core::social::{self, SocialOptions};
use uncapture_core::{keys, reader, web, FontSet, Rng, Style, Template};
use wasm_bindgen::prelude::*;

type Out = Result<String, JsError>;

fn fail(e: impl ToString) -> JsError {
    JsError::new(&e.to_string())
}

fn json(value: &impl Serialize) -> Out {
    serde_json::to_string(value).map_err(fail)
}

// ---- template font ----------------------------------------------------------------

struct Fonts {
    set: Rc<FontSet>,
    custom: bool,
}

thread_local! {
    static FONTS: RefCell<Option<Fonts>> = const { RefCell::new(None) };
}

fn fonts() -> Result<Rc<FontSet>, JsError> {
    FONTS.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = Some(Fonts { set: Rc::new(FontSet::bundled().map_err(fail)?), custom: false });
        }
        Ok(slot.as_ref().map(|f| f.set.clone()).expect("just set"))
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FontInfo {
    label: String,
    custom: bool,
    error: Option<String>,
    glyphs: usize,
}

/// The template font in use, as the desktop `FontInfo`.
#[wasm_bindgen]
pub fn font_info() -> Out {
    let set = fonts()?;
    let custom = FONTS.with(|cell| cell.borrow().as_ref().is_some_and(|f| f.custom));
    json(&FontInfo { label: set.label.clone(), custom, error: None, glyphs: set.get(Style::Regular).glyph_count() })
}

/// Go back to the bundled Liberation Sans family.
#[wasm_bindgen]
pub fn use_bundled_font() -> Out {
    let set = FontSet::bundled().map_err(fail)?;
    FONTS.with(|cell| *cell.borrow_mut() = Some(Fonts { set: Rc::new(set), custom: false }));
    font_info()
}

/// Use a font file the person picked as the template for every style.
#[wasm_bindgen]
pub fn use_custom_font(bytes: &[u8]) -> Out {
    let template = Template::parse(bytes).map_err(fail)?;
    FONTS.with(|cell| *cell.borrow_mut() = Some(Fonts { set: Rc::new(FontSet::single(template)), custom: true }));
    font_info()
}

// ---- constants & keys -------------------------------------------------------------

#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").into()
}

#[wasm_bindgen]
pub fn default_notice() -> String {
    web::DEFAULT_NOTICE.into()
}

#[wasm_bindgen]
pub fn default_reader_label() -> String {
    reader::DEFAULT_LABEL.into()
}

#[wasm_bindgen]
pub fn new_key() -> String {
    keys::generate(&mut Rng::secure())
}

/// A pasted key in its canonical form, or `undefined` if it isn't valid.
#[wasm_bindgen]
pub fn parse_key(input: &str) -> Option<String> {
    keys::parse(input)
}

#[wasm_bindgen]
pub fn mask_key(code: &str) -> String {
    keys::mask(code)
}

#[wasm_bindgen]
pub fn new_secret() -> String {
    mark::new_secret(&mut Rng::secure())
}

// ---- social -------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SocialView {
    text: String,
    scraped: String,
    characters: usize,
    scrambled: usize,
}

#[wasm_bindgen]
pub fn obscure_social(text: &str, lookalikes: bool, joiners: bool, reorder: bool) -> Out {
    let options = SocialOptions { lookalikes, joiners, reorder };
    let r = social::obscure(text, &options, &mut Rng::secure()).map_err(fail)?;
    json(&SocialView { text: r.text, scraped: r.scraped, characters: r.characters, scrambled: r.scrambled })
}

// ---- web ----------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WebView {
    family: String,
    style: Style,
    encoded: String,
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
    unscrambled: bool,
    scraped: String,
    codes: String,
}

/// The first `limit` visible code points, as in the desktop app.
fn code_points(text: &str, limit: usize) -> String {
    let visible: Vec<char> = text.chars().filter(|&c| !social::is_invisible(c) && !c.is_whitespace()).collect();
    let mut out: Vec<String> = visible.iter().take(limit).map(|c| format!("U+{:04X}", *c as u32)).collect();
    if visible.len() > limit {
        out.push("…".into());
    }
    out.join(" ")
}

#[wasm_bindgen]
pub fn obscure_web(text: &str, style: &str, key: Option<String>, notice: Option<String>, frames: u8, reader: Option<String>) -> Out {
    let style = Style::parse(style).ok_or_else(|| fail("Unknown font style."))?;
    let set = fonts()?;
    let options = web::WebOptions { style, key: key.as_deref(), notice: notice.as_deref(), frames, reader: reader.as_deref() };
    let r = web::obscure(text, set.get(style), &options, &mut Rng::secure()).map_err(fail)?;
    json(&WebView {
        scraped: social::scraped_view(&r.encoded),
        codes: code_points(&r.encoded, 48),
        family: r.family,
        style: r.style,
        encoded: r.encoded,
        frames: r.frames,
        font_base64: r.font_base64,
        filename: r.filename,
        css: r.css,
        embedded_css: r.embedded_css,
        html: r.html,
        document: r.document,
        substituted: r.coverage.substituted,
        unsupported: r.coverage.unsupported,
        glyphs: r.glyphs,
        unscrambled: r.unscrambled,
    })
}

/// Rebuilds a history entry's web outputs from its saved font, like `get_history`.
/// `input` and `reader` (the button's wording) are for entries made with a plain text button.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn rebuild_web(
    family: &str,
    style: &str,
    encoded: &str,
    font: &[u8],
    frames: u8,
    notice: Option<String>,
    substituted: usize,
    unsupported: usize,
    glyphs: usize,
    input: &str,
    reader: Option<String>,
) -> Out {
    let frames = web::split_frames(encoded, font, frames).unwrap_or_default();
    let sealed = reader.map(|label| reader::seal(&web::plain_text(input).0, &label, &mut Rng::secure()));
    let out = web::outputs(family, encoded, &frames, font, notice.as_deref(), sealed.as_ref());
    json(&WebView {
        scraped: social::scraped_view(encoded),
        codes: code_points(encoded, 48),
        family: family.into(),
        style: Style::parse(style).unwrap_or_default(),
        encoded: encoded.into(),
        frames,
        font_base64: out.font_base64,
        filename: out.filename,
        css: out.css,
        embedded_css: out.embedded_css,
        html: out.html,
        document: out.document,
        substituted,
        unsupported,
        glyphs,
        unscrambled: false,
    })
}

// ---- documents ------------------------------------------------------------------------

/// A protected document: the new PDF and its summary.
#[wasm_bindgen]
pub struct Protected {
    pdf: Vec<u8>,
    summary: DocumentSummary,
}

#[wasm_bindgen]
impl Protected {
    #[wasm_bindgen(getter)]
    pub fn pdf(&self) -> Vec<u8> {
        self.pdf.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn summary(&self) -> Out {
        json(&self.summary)
    }
}

#[wasm_bindgen]
pub fn protect_document(bytes: &[u8], file_name: &str, decoys: bool, shuffle: bool, rights_line: bool) -> Result<Protected, JsError> {
    let set = fonts()?;
    let options = DocumentOptions { decoys, shuffle, rights_line };
    let p = document::protect(bytes, file_name, &set, &options, &mut Rng::secure()).map_err(fail)?;
    Ok(Protected { pdf: p.pdf, summary: p.summary })
}

// ---- your site ----------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SiteView {
    origin: String,
    settings: SiteSettings,
    files: Vec<SiteFile>,
    checks: String,
}

/// The Mark files and the Gate worker for `settings` (JSON of `SiteSettings`).
#[wasm_bindgen]
pub fn make_site_files(settings: &str, secret: &str) -> Out {
    let settings: SiteSettings = serde_json::from_str(settings).map_err(fail)?;
    let site = Site::new(&settings).map_err(fail)?;
    let files = site.files(secret).map_err(fail)?;
    json(&SiteView { origin: site.origin.clone(), checks: site.checks(), settings: site.settings, files })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_points_are_capped() {
        assert_eq!(code_points("ab c", 2), "U+0061 U+0062 …");
    }
}
