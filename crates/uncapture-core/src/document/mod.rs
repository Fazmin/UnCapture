//! Document mode: rebuild a PDF or Word file as a PDF that looks the same but
//! copies out as symbols.
//!
//! Both inputs are reduced to the same page model (characters with a position
//! and size), then [`pdf_out`] draws them with Shards fonts. Images, lines and
//! colours are not carried over: this is text only.

mod docx;
mod pdf_in;
mod pdf_out;

use serde::{Deserialize, Serialize};

use crate::{Error, FontSet, Result, Rng, Style, MAX_DOCUMENT_BYTES};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentOptions {
    /// Add invisible decoy words that text extractors pick up (an optional extra).
    #[serde(default)]
    pub decoys: bool,
    /// Draw characters in random order instead of reading order (an optional extra).
    #[serde(default)]
    pub shuffle: bool,
    /// Print a small text-and-data-mining rights line at the foot of every page.
    #[serde(default = "yes")]
    pub rights_line: bool,
}

fn yes() -> bool {
    true
}

impl Default for DocumentOptions {
    fn default() -> Self {
        Self { decoys: false, shuffle: false, rights_line: true }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Pdf,
    Docx,
}

#[derive(Clone, Debug, Serialize)]
pub struct DocumentSummary {
    pub kind: SourceKind,
    pub pages: usize,
    /// Visible characters found in the source.
    pub characters: usize,
    /// Characters redrawn in a cipher font.
    pub obscured: usize,
    /// Characters the template font can't draw, left out of the output.
    pub dropped: usize,
    /// Size of the protected PDF.
    pub bytes: usize,
}

pub struct Protected {
    pub pdf: Vec<u8>,
    pub summary: DocumentSummary,
}

/// One page: its media box and the characters on it.
#[derive(Clone, Debug)]
pub(crate) struct Page {
    pub media_box: [f64; 4],
    pub rotate: i64,
    pub glyphs: Vec<Placed>,
}

/// A character to draw. The glyph is scaled to `size`, shifted right by
/// `dx` (in em, before scaling), stretched horizontally to `width_em` if
/// given, then transformed by `matrix` into page space.
#[derive(Clone, Debug)]
pub(crate) struct Placed {
    pub ch: char,
    pub style: Style,
    pub matrix: [f64; 6],
    pub size: f64,
    pub dx: f64,
    pub width_em: Option<f64>,
}

pub fn detect(bytes: &[u8], file_name: &str) -> Result<SourceKind> {
    let lower = file_name.to_ascii_lowercase();
    if bytes.starts_with(b"%PDF") || (lower.ends_with(".pdf") && bytes.windows(4).take(1024).any(|w| w == b"%PDF")) {
        return Ok(SourceKind::Pdf);
    }
    if bytes.starts_with(b"PK\x03\x04") && (lower.ends_with(".docx") || lower.ends_with(".docm")) {
        return Ok(SourceKind::Docx);
    }
    if lower.ends_with(".doc") {
        return Err(Error::Input("That's an older Word file (.doc). Open it in Word and save it as .docx first.".into()));
    }
    Err(Error::Input("That isn't a PDF or a Word document (.docx).".into()))
}

pub fn protect(
    bytes: &[u8],
    file_name: &str,
    fonts: &FontSet,
    options: &DocumentOptions,
    rng: &mut Rng,
) -> Result<Protected> {
    if bytes.len() > MAX_DOCUMENT_BYTES {
        return Err(Error::Input(format!("That file is over {} MB.", MAX_DOCUMENT_BYTES / (1024 * 1024))));
    }
    let kind = detect(bytes, file_name)?;
    let pages = match kind {
        SourceKind::Pdf => pdf_in::read(bytes)?,
        SourceKind::Docx => docx::read(bytes, fonts)?,
    };
    if pages.iter().all(|p| p.glyphs.is_empty()) {
        return Err(Error::Input(match kind {
            SourceKind::Pdf => "No selectable text found. This looks like a scanned PDF; UnCapture needs PDFs with real text.".into(),
            SourceKind::Docx => "That document has no text to protect.".into(),
        }));
    }
    let (pdf, stats) = pdf_out::write(&pages, fonts, options, rng)?;
    Ok(Protected {
        summary: DocumentSummary {
            kind,
            pages: pages.len(),
            characters: stats.characters,
            obscured: stats.obscured,
            dropped: stats.dropped,
            bytes: pdf.len(),
        },
        pdf,
    })
}

/// `a × b` for PDF matrices `[a b c d e f]`.
pub(crate) fn multiply(a: [f64; 6], b: [f64; 6]) -> [f64; 6] {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

#[cfg(test)]
mod tests;
