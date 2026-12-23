//! Template fonts and the cipher fonts built from them.
//!
//! A [`Template`] is any TrueType/OpenType font whose licence allows
//! embedding. UnCapture reads the outlines of the characters it can obscure,
//! then [`shards`] cuts each one into meaningless fragments and writes a
//! brand-new TrueType font that draws them at random private-use code points.
//! ([`build_cipher`], the v0.1 one-glyph-per-letter font, is kept for comparison tests.)

mod cipher;
mod outline;
mod sfnt;
pub mod shards;
pub mod woff;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ttf_parser::{Face, GlyphId, Permissions};

pub use cipher::{build_cipher, CipherFont, CipherRequest};
pub use shards::{ShardFont, ShardPlanner};
pub use outline::{Contour, Point};

use crate::{Error, Result};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Style {
    #[default]
    Regular,
    Bold,
    Italic,
    BoldItalic,
}

impl Style {
    pub const ALL: [Style; 4] = [Style::Regular, Style::Bold, Style::Italic, Style::BoldItalic];

    pub fn from_flags(bold: bool, italic: bool) -> Self {
        match (bold, italic) {
            (false, false) => Style::Regular,
            (true, false) => Style::Bold,
            (false, true) => Style::Italic,
            (true, true) => Style::BoldItalic,
        }
    }

    pub fn is_bold(self) -> bool {
        matches!(self, Style::Bold | Style::BoldItalic)
    }

    pub fn is_italic(self) -> bool {
        matches!(self, Style::Italic | Style::BoldItalic)
    }

    /// Appended to family names.
    pub fn suffix(self) -> &'static str {
        match self {
            Style::Regular => "",
            Style::Bold => "Bold",
            Style::Italic => "Italic",
            Style::BoldItalic => "BoldItalic",
        }
    }

    /// The OpenType subfamily name.
    pub fn subfamily(self) -> &'static str {
        match self {
            Style::Regular => "Regular",
            Style::Bold => "Bold",
            Style::Italic => "Italic",
            Style::BoldItalic => "Bold Italic",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "regular" => Style::Regular,
            "bold" => Style::Bold,
            "italic" => Style::Italic,
            "bold-italic" => Style::BoldItalic,
            _ => return None,
        })
    }
}

/// Printable ASCII, Latin-1, Latin Extended-A and common typographic punctuation.
fn western_charset() -> impl Iterator<Item = char> {
    const RANGES: [(u32, u32); 5] = [(0x21, 0x7E), (0xA1, 0xAC), (0xAE, 0xFF), (0x100, 0x17F), (0x218, 0x21B)];
    const EXTRA: [char; 17] = [
        '\u{2013}', '\u{2014}', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201C}', '\u{201D}', '\u{201E}', '\u{2020}',
        '\u{2021}', '\u{2022}', '\u{2026}', '\u{2030}', '\u{2039}', '\u{203A}', '\u{20AC}', '\u{2122}',
    ];
    RANGES
        .into_iter()
        .flat_map(|(start, end)| (start..=end).filter_map(char::from_u32))
        .chain(EXTRA)
}

/// Every character a one-off cipher font can carry: [`western_charset`] plus the
/// other alphabets that need no shaping and run left to right, so drawing each
/// letter on its own looks right. A template only offers those it has glyphs for:
/// the bundled font covers Greek and Cyrillic, and a custom font can add
/// Vietnamese, Armenian or Georgian.
pub fn cipher_charset() -> impl Iterator<Item = char> {
    const LETTERS: [(u32, u32); 8] = [
        (0x180, 0x24F),   // Latin Extended-B
        (0x370, 0x3FF),   // Greek
        (0x400, 0x52F),   // Cyrillic and its supplement
        (0x531, 0x58F),   // Armenian
        (0x10A0, 0x10FF), // Georgian
        (0x1C90, 0x1CBF), // Georgian capitals
        (0x1E00, 0x1EFF), // Latin Extended Additional (Vietnamese)
        (0x1F00, 0x1FFF), // Greek Extended
    ];
    // Horizontal bar, prime marks, minus, numero sign and currency signs.
    const SYMBOLS: [(u32, u32); 6] =
        [(0x2015, 0x2015), (0x2032, 0x2033), (0x20A0, 0x20AB), (0x20AD, 0x20C0), (0x2116, 0x2116), (0x2212, 0x2212)];
    let western = |c: char| matches!(c, '\u{218}'..='\u{21B}');
    western_charset()
        .chain(LETTERS.into_iter().flat_map(|(a, b)| (a..=b).filter_map(char::from_u32)).filter(move |&c| c.is_alphanumeric() && !western(c)))
        .chain(SYMBOLS.into_iter().flat_map(|(a, b)| (a..=b).filter_map(char::from_u32)))
}

/// The smaller set used for keyed (shared) fonts, which must carry every
/// character up front: ASCII, Latin-1 and typographic punctuation.
///
/// This set is frozen. People host the font a key builds, and any change here
/// would rebuild a different font under the same name.
pub fn keyed_charset() -> impl Iterator<Item = char> {
    western_charset().filter(|&c| (c as u32) < 0x100 || (c as u32) >= 0x2000)
}

#[derive(Clone, Debug)]
pub struct Glyph {
    pub advance: u16,
    pub contours: Vec<Contour>,
}

/// A parsed template font: metrics plus outlines for the cipher charset.
#[derive(Clone, Debug)]
pub struct Template {
    pub name: String,
    pub units_per_em: u16,
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
    pub cap_height: i16,
    pub x_height: i16,
    pub italic_angle: f32,
    pub underline_position: i16,
    pub underline_thickness: i16,
    pub weight: u16,
    pub monospace: bool,
    /// OS/2 fsType carried into generated fonts (never "restricted").
    pub fs_type: u16,
    pub space_advance: u16,
    pub notdef: Glyph,
    glyphs: BTreeMap<char, Glyph>,
}

impl Template {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let face = Face::parse(bytes, 0).map_err(|e| Error::Font(format!("not a usable font file ({e})")))?;
        let fs_type = match face.permissions() {
            Some(Permissions::Restricted) => return Err(Error::FontRestricted),
            Some(Permissions::PreviewAndPrint) => 0x0004,
            Some(Permissions::Editable) => 0x0008,
            Some(Permissions::Installable) | None => 0,
        };
        let upem = face.units_per_em();

        let mut glyphs = BTreeMap::new();
        for c in cipher_charset() {
            let Some(id) = face.glyph_index(c).filter(|id| id.0 != 0) else { continue };
            let contours = outline::extract(&face, id);
            let advance = face.glyph_hor_advance(id).unwrap_or(0);
            if advance > 0 && !contours.is_empty() {
                glyphs.insert(c, Glyph { advance, contours });
            }
        }
        let letters = ('a'..='z').chain('A'..='Z').filter(|c| glyphs.contains_key(c)).count();
        if letters < 52 {
            return Err(Error::Font("the font doesn't include the basic Latin alphabet".into()));
        }

        let name = face
            .names()
            .into_iter()
            .filter(|n| n.name_id == ttf_parser::name_id::FULL_NAME || n.name_id == ttf_parser::name_id::FAMILY)
            .find_map(|n| n.to_string())
            .unwrap_or_else(|| "Custom font".into());
        let underline = face.underline_metrics();
        let space_advance = face
            .glyph_index(' ')
            .and_then(|id| face.glyph_hor_advance(id))
            .unwrap_or(upem / 4);

        Ok(Self {
            name,
            units_per_em: upem,
            ascender: face.ascender(),
            descender: face.descender(),
            line_gap: face.line_gap(),
            cap_height: face.capital_height().unwrap_or((upem as f32 * 0.7) as i16),
            x_height: face.x_height().unwrap_or((upem as f32 * 0.5) as i16),
            italic_angle: face.italic_angle(),
            underline_position: underline.map(|m| m.position).unwrap_or(-(upem as i16) / 10),
            underline_thickness: underline.map(|m| m.thickness).unwrap_or((upem / 20) as i16),
            weight: face.weight().to_number(),
            monospace: face.is_monospaced(),
            fs_type,
            space_advance,
            notdef: Glyph {
                advance: face.glyph_hor_advance(GlyphId(0)).unwrap_or(upem / 2),
                contours: outline::extract(&face, GlyphId(0)),
            },
            glyphs,
        })
    }

    pub fn glyph(&self, c: char) -> Option<&Glyph> {
        self.glyphs.get(&c)
    }

    pub fn supports(&self, c: char) -> bool {
        self.glyphs.contains_key(&c)
    }

    /// Advance width in font units; spaces use the space advance.
    pub fn advance(&self, c: char) -> Option<u16> {
        if c == ' ' || c == '\u{00A0}' {
            return Some(self.space_advance);
        }
        self.glyphs.get(&c).map(|g| g.advance)
    }

    /// Advance as a fraction of the em.
    pub fn advance_em(&self, c: char) -> Option<f64> {
        self.advance(c).map(|a| f64::from(a) / f64::from(self.units_per_em))
    }

    pub fn chars(&self) -> impl Iterator<Item = char> + '_ {
        self.glyphs.keys().copied()
    }

    pub fn glyph_count(&self) -> usize {
        self.glyphs.len()
    }
}

/// Templates for the four styles. Missing styles fall back to the nearest one.
pub struct FontSet {
    pub label: String,
    regular: Template,
    bold: Option<Template>,
    italic: Option<Template>,
    bold_italic: Option<Template>,
}

impl FontSet {
    /// The bundled Liberation Sans family (see fonts/LICENSE_LIBERATION.txt).
    pub fn bundled() -> Result<Self> {
        Ok(Self {
            label: "Liberation Sans (bundled)".into(),
            regular: Template::parse(include_bytes!("../../fonts/LiberationSans-Regular.ttf"))?,
            bold: Some(Template::parse(include_bytes!("../../fonts/LiberationSans-Bold.ttf"))?),
            italic: Some(Template::parse(include_bytes!("../../fonts/LiberationSans-Italic.ttf"))?),
            bold_italic: Some(Template::parse(include_bytes!("../../fonts/LiberationSans-BoldItalic.ttf"))?),
        })
    }

    /// A single custom font used for every style.
    pub fn single(template: Template) -> Self {
        Self { label: template.name.clone(), regular: template, bold: None, italic: None, bold_italic: None }
    }

    /// The style whose template is actually used for `style`.
    pub fn resolve(&self, style: Style) -> Style {
        let order: &[Style] = match style {
            Style::Regular => &[],
            Style::Bold => &[Style::Bold],
            Style::Italic => &[Style::Italic],
            Style::BoldItalic => &[Style::BoldItalic, Style::Bold, Style::Italic],
        };
        order.iter().copied().find(|&s| self.has(s)).unwrap_or(Style::Regular)
    }

    pub fn get(&self, style: Style) -> &Template {
        match self.resolve(style) {
            Style::Bold => self.bold.as_ref(),
            Style::Italic => self.italic.as_ref(),
            Style::BoldItalic => self.bold_italic.as_ref(),
            Style::Regular => None,
        }
        .unwrap_or(&self.regular)
    }

    pub fn has(&self, style: Style) -> bool {
        match style {
            Style::Regular => true,
            Style::Bold => self.bold.is_some(),
            Style::Italic => self.italic.is_some(),
            Style::BoldItalic => self.bold_italic.is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_fonts_parse() {
        let set = FontSet::bundled().unwrap();
        for style in Style::ALL {
            let t = set.get(style);
            assert!(t.glyph_count() > 250, "{style:?} has {} glyphs", t.glyph_count());
            assert!(t.supports('a') && t.supports('€') && t.supports('—'));
            assert!("Привіт Ґанок Łódź Γειά σου №".chars().filter(|c| *c != ' ').all(|c| t.supports(c)), "{style:?} draws Greek and Cyrillic");
            assert!(!t.supports(' '));
            assert!(t.advance(' ').unwrap() > 0);
        }
        assert!(set.has(Style::BoldItalic));
    }

    #[test]
    fn charset_has_no_repeats_and_no_combining_marks() {
        let all: Vec<char> = cipher_charset().collect();
        let unique: std::collections::BTreeSet<char> = all.iter().copied().collect();
        assert_eq!(all.len(), unique.len());
        assert!(!unique.contains(&'\u{483}'), "combining marks can't be drawn on their own");
    }

    #[test]
    fn style_parse_accepts_the_names_the_app_sends() {
        for (name, style) in
            [("regular", Style::Regular), ("bold", Style::Bold), ("italic", Style::Italic), ("bold-italic", Style::BoldItalic)]
        {
            assert_eq!(Style::parse(name), Some(style));
        }
        assert_eq!(Style::parse("heavy"), None);
    }

    #[test]
    fn single_template_resolves_every_style_to_regular() {
        let set = FontSet::bundled().unwrap();
        assert_eq!(set.resolve(Style::BoldItalic), Style::BoldItalic);
        let single = FontSet::single(set.get(Style::Regular).clone());
        for style in Style::ALL {
            assert_eq!(single.resolve(style), Style::Regular);
        }
    }
}
