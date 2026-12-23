//! UnCapture core: the obscuring engine behind the desktop app.
//!
//! Three techniques, one per destination, plus [`mark`] (machine-readable
//! opt-out files and the Cloudflare gate for a writer's own site):
//!
//! * [`social`]: plain-text perturbation for places that only keep plain text
//!   (LinkedIn, Substack, email). Lookalike letters, invisible joiners and
//!   bidi-reversed chunks make copied text a jumble while it still *displays*
//!   normally in any font.
//! * [`web`]: a one-off "Shards" font. Every letter is drawn by two or three
//!   private-use code points whose glyphs are meaningless fragments of it, so
//!   no code point stands for a letter (see [`font::shards`]).
//! * [`document`]: rebuilds a PDF or Word file as a PDF drawn with Shards
//!   fonts, with a visible rights line and a TDM reservation in its metadata.

pub mod document;
pub mod error;
pub mod font;
pub mod keys;
pub mod mark;
pub mod reader;
pub mod rng;
pub mod social;
pub mod web;

pub use error::{Error, Result};
pub use font::{FontSet, Style, Template};
pub use rng::Rng;

/// Longest text the Social and Web modes accept, in characters.
pub const MAX_INPUT_CHARS: usize = 100_000;

/// Largest document the Document mode accepts, in bytes.
pub const MAX_DOCUMENT_BYTES: usize = 50 * 1024 * 1024;

pub(crate) fn check_text(text: &str) -> Result<()> {
    if text.trim().is_empty() {
        return Err(Error::Input("Write something first.".into()));
    }
    let count = text.chars().count();
    if count > MAX_INPUT_CHARS {
        return Err(Error::Input(format!(
            "That's too long: {count} characters. The limit is {MAX_INPUT_CHARS}."
        )));
    }
    Ok(())
}
