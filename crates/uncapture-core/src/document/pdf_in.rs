//! Reads positioned characters from a PDF with `pdf-extract`.

use std::panic::{catch_unwind, AssertUnwindSafe};

use pdf_extract::{Document, MediaBox, OutputDev, OutputError, Transform};
use unicode_normalization::UnicodeNormalization;

use super::{Page, Placed};
use crate::social::is_invisible;
use crate::{Error, Result, Style};

pub(crate) fn read(bytes: &[u8]) -> Result<Vec<Page>> {
    let mut doc = Document::load_mem(bytes).map_err(|e| Error::Pdf(e.to_string()))?;
    if doc.is_encrypted() && doc.decrypt("").is_err() {
        return Err(Error::Input("This PDF is password-protected. Remove the password and try again.".into()));
    }
    let rotations: Vec<i64> = doc
        .get_pages()
        .values()
        .map(|&id| {
            doc.get_object(id)
                .and_then(|o| o.as_dict())
                .and_then(|d| d.get(b"Rotate"))
                .and_then(|r| r.as_i64())
                .unwrap_or(0)
        })
        .collect();

    let mut collector = Collector::default();
    // pdf-extract panics on some malformed files rather than returning errors.
    let outcome = catch_unwind(AssertUnwindSafe(|| pdf_extract::output_doc(&doc, &mut collector)));
    match outcome {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(Error::Pdf(format!("{e:?}"))),
        Err(_) => return Err(Error::Pdf("its structure isn't supported".into())),
    }
    let mut pages = collector.pages;
    for (page, rotate) in pages.iter_mut().zip(rotations) {
        page.rotate = rotate;
    }
    Ok(pages)
}

#[derive(Default)]
struct Collector {
    pages: Vec<Page>,
    current: Option<Page>,
}

impl OutputDev for Collector {
    fn begin_page(&mut self, _page: u32, media_box: &MediaBox, _art: Option<(f64, f64, f64, f64)>) -> std::result::Result<(), OutputError> {
        self.current = Some(Page {
            media_box: [media_box.llx, media_box.lly, media_box.urx, media_box.ury],
            rotate: 0,
            glyphs: Vec::new(),
        });
        Ok(())
    }

    fn end_page(&mut self) -> std::result::Result<(), OutputError> {
        if let Some(page) = self.current.take() {
            self.pages.push(page);
        }
        Ok(())
    }

    fn output_character(
        &mut self,
        trm: &Transform,
        width: f64,
        _spacing: f64,
        font_size: f64,
        text: &str,
    ) -> std::result::Result<(), OutputError> {
        let Some(page) = self.current.as_mut() else { return Ok(()) };
        let chars: Vec<char> = text.nfc().collect();
        if chars.is_empty() || !font_size.is_finite() || font_size == 0.0 {
            return Ok(());
        }
        // Ligatures ("ﬁ" decoded as "fi") share the glyph's width.
        let each = width / chars.len() as f64;
        let matrix = [trm.m11, trm.m12, trm.m21, trm.m22, trm.m31, trm.m32];
        for (k, ch) in chars.into_iter().enumerate() {
            if ch.is_whitespace() || ch.is_control() || is_invisible(ch) {
                continue;
            }
            page.glyphs.push(Placed {
                ch,
                style: Style::Regular,
                matrix,
                size: font_size,
                dx: k as f64 * each,
                width_em: (each > 0.0).then_some(each),
            });
        }
        Ok(())
    }

    fn begin_word(&mut self) -> std::result::Result<(), OutputError> {
        Ok(())
    }

    fn end_word(&mut self) -> std::result::Result<(), OutputError> {
        Ok(())
    }

    fn end_line(&mut self) -> std::result::Result<(), OutputError> {
        Ok(())
    }
}
