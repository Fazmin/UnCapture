//! Builds a cipher font: each character's outline, varied, mapped to a random
//! private-use code point.

use std::collections::{HashMap, HashSet};

use super::outline::Point;
use super::sfnt::{self, EncodedGlyph, FontInfo, IPoint};
use super::{Style, Template};
use crate::{Error, Result, Rng};

/// First and last code points of the Basic Multilingual Plane private-use area.
pub const PUA_START: u32 = 0xE000;
pub const PUA_END: u32 = 0xF8FF;

/// Fixed glyph ids in every cipher font (glyph 0 is always .notdef).
pub const GID_SPACE: u16 = 1;
pub const GID_INVISIBLE: u16 = 2;
const FIRST_CIPHER_GID: u16 = 3;

/// Code points drawn as nothing, so joiners and bidi controls never show as boxes.
pub(crate) const INVISIBLE: [u32; 21] = [
    0x034F, 0x200B, 0x200C, 0x200D, 0x200E, 0x200F, 0x202A, 0x202B, 0x202C, 0x202D, 0x202E, 0x2060, 0x2061,
    0x2062, 0x2063, 0x2064, 0x2066, 0x2067, 0x2068, 0x2069, 0xFEFF,
];

/// Chance (percent) of splitting each outline segment in two.
const SPLIT_CHANCE: u32 = 35;

pub struct CipherRequest<'a> {
    pub template: &'a Template,
    /// Characters to include. Unsupported characters and duplicates are ignored.
    pub chars: Vec<char>,
    pub family: String,
    pub style: Style,
    /// Private-use code points that must not be assigned (they already occur in the text).
    pub reserved: HashSet<u32>,
}

pub struct CipherFont {
    pub family: String,
    pub style: Style,
    pub bytes: Vec<u8>,
    pub units_per_em: u16,
    pub ascender: i16,
    pub descender: i16,
    pub cap_height: i16,
    pub italic_angle: f32,
    /// xMin, yMin, xMax, yMax over all glyphs.
    pub bbox: [i16; 4],
    /// Plain character to its private-use alias.
    pub alias: HashMap<char, char>,
    /// Plain character to its glyph id.
    pub glyph_of: HashMap<char, u16>,
    /// Advance width per glyph id.
    pub advances: Vec<u16>,
    /// Private-use alias per glyph id, where there is one.
    pub alias_of_gid: Vec<Option<char>>,
}

impl CipherFont {
    pub fn glyph_count(&self) -> usize {
        self.advances.len()
    }

    /// Replace every supported character with its alias.
    pub fn encode_char(&self, c: char) -> Option<char> {
        self.alias.get(&c).copied()
    }
}

pub fn build_cipher(request: CipherRequest<'_>, rng: &mut Rng) -> Result<CipherFont> {
    let template = request.template;
    let mut chars: Vec<char> = request.chars.into_iter().filter(|&c| template.supports(c)).collect();
    chars.sort_unstable();
    chars.dedup();
    if chars.is_empty() {
        return Err(Error::Input("None of these characters can be drawn by the cipher font.".into()));
    }

    let mut pool: Vec<u32> = (PUA_START..=PUA_END).filter(|cp| !request.reserved.contains(cp)).collect();
    if pool.len() < chars.len() {
        return Err(Error::Input("The text uses too many private-use characters to obscure.".into()));
    }
    let mut assigned: Vec<(char, char)> = chars
        .iter()
        .map(|&c| {
            let cp = pool.swap_remove(rng.index(pool.len()));
            (c, char::from_u32(cp).expect("PUA code points are valid chars"))
        })
        .collect();
    // Glyph order must not reveal the character order.
    rng.shuffle(&mut assigned);

    let upem = template.units_per_em;
    let jitter = i32::from(upem / 500).max(1);

    let mut glyphs: Vec<EncodedGlyph> = Vec::with_capacity(assigned.len() + 3);
    let mut advances: Vec<u16> = Vec::with_capacity(assigned.len() + 3);
    glyphs.push(sfnt::encode_glyph(&to_int(&template.notdef.contours)));
    advances.push(template.notdef.advance);
    glyphs.push(sfnt::encode_glyph(&[]));
    advances.push(template.space_advance);
    glyphs.push(sfnt::encode_glyph(&[]));
    advances.push(0);

    let mut alias = HashMap::with_capacity(assigned.len());
    let mut glyph_of = HashMap::with_capacity(assigned.len());
    let mut alias_of_gid = vec![None, None, None];
    let mut cmap: Vec<(u32, u16)> = vec![(0x20, GID_SPACE), (0xA0, GID_SPACE)];
    cmap.extend(INVISIBLE.iter().map(|&cp| (cp, GID_INVISIBLE)));

    for (i, &(plain, pua)) in assigned.iter().enumerate() {
        let gid = FIRST_CIPHER_GID + u16::try_from(i).map_err(|_| Error::Font("too many glyphs".into()))?;
        let source = template.glyph(plain).expect("filtered to supported characters");
        let mut contours: Vec<Vec<IPoint>> =
            source.contours.iter().map(|c| vary_contour(c, jitter, rng)).collect();
        rng.shuffle(&mut contours);
        glyphs.push(sfnt::encode_glyph(&contours));
        advances.push(source.advance);
        alias.insert(plain, pua);
        glyph_of.insert(plain, gid);
        alias_of_gid.push(Some(pua));
        cmap.push((pua as u32, gid));
    }
    cmap.sort_unstable();

    let info = FontInfo { template, family: &request.family, style: request.style };
    let (bytes, bbox) = sfnt::write_font(&info, &glyphs, &advances, &cmap);

    Ok(CipherFont {
        family: request.family,
        style: request.style,
        bytes,
        units_per_em: upem,
        ascender: template.ascender,
        descender: template.descender,
        cap_height: template.cap_height,
        italic_angle: template.italic_angle,
        bbox,
        alias,
        glyph_of,
        advances,
        alias_of_gid,
    })
}

fn to_int(contours: &[Vec<Point>]) -> Vec<Vec<IPoint>> {
    contours
        .iter()
        .map(|c| c.iter().map(|p| IPoint { x: clamp16(p.x.round() as i32), y: clamp16(p.y.round() as i32), on: p.on }).collect())
        .collect()
}

fn clamp16(v: i32) -> i32 {
    v.clamp(i32::from(i16::MIN), i32::from(i16::MAX))
}

fn mid(a: Point, b: Point, on: bool) -> Point {
    Point { x: (a.x + b.x) / 2.0, y: (a.y + b.y) / 2.0, on }
}

/// Re-draw one contour so it renders the same but is encoded differently:
/// some segments are split in two (which leaves the shape unchanged), every
/// point moves by a couple of font units, and the start point rotates.
fn vary_contour(contour: &[Point], jitter: i32, rng: &mut Rng) -> Vec<IPoint> {
    let n = contour.len();
    let mut out: Vec<Point> = Vec::with_capacity(n * 2);
    let mut i = 0;
    while i < n {
        let p0 = contour[i];
        let p1 = contour[(i + 1) % n];
        out.push(p0);
        if p1.on {
            if rng.chance(SPLIT_CHANCE) {
                out.push(mid(p0, p1, true));
            }
            i += 1;
        } else {
            let p2 = contour[(i + 2) % n];
            if rng.chance(SPLIT_CHANCE) {
                // De Casteljau at t = 0.5: the same curve as two quadratics.
                let c1 = mid(p0, p1, false);
                let c2 = mid(p1, p2, false);
                out.extend([c1, mid(c1, c2, true), c2]);
            } else {
                out.push(p1);
            }
            i += 2;
        }
    }

    let points: Vec<IPoint> = out
        .iter()
        .map(|p| IPoint {
            x: clamp16(p.x.round() as i32 + rng.between(-jitter, jitter)),
            y: clamp16(p.y.round() as i32 + rng.between(-jitter, jitter)),
            on: p.on,
        })
        .collect();
    let starts: Vec<usize> = points.iter().enumerate().filter(|(_, p)| p.on).map(|(i, _)| i).collect();
    if starts.is_empty() {
        return points;
    }
    let start = *rng.pick(&starts);
    points[start..].iter().chain(&points[..start]).copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::FontSet;

    fn request<'a>(template: &'a Template, text: &str) -> CipherRequest<'a> {
        CipherRequest {
            template,
            chars: text.chars().collect(),
            family: "UnCaptureTEST".into(),
            style: Style::Regular,
            reserved: HashSet::new(),
        }
    }

    #[test]
    fn builds_a_font_ttf_parser_can_read() {
        let set = FontSet::bundled().unwrap();
        let mut rng = Rng::from_seed([2; 32]);
        let font = build_cipher(request(set.get(Style::Regular), "Hello, World — “quoted” €5"), &mut rng).unwrap();

        let face = ttf_parser::Face::parse(&font.bytes, 0).expect("generated font parses");
        assert_eq!(face.number_of_glyphs() as usize, font.glyph_count());
        assert_eq!(face.units_per_em(), set.get(Style::Regular).units_per_em);
        for (plain, pua) in &font.alias {
            assert!((PUA_START..=PUA_END).contains(&(*pua as u32)));
            let gid = face.glyph_index(*pua).expect("alias is mapped");
            assert_eq!(gid.0, font.glyph_of[plain]);
            assert!(face.glyph_bounding_box(gid).is_some(), "{plain:?} has an outline");
        }
        // The plain characters themselves are not in the font.
        assert!(face.glyph_index('H').is_none());
        assert_eq!(face.glyph_index(' ').map(|g| g.0), Some(GID_SPACE));
        assert_eq!(face.glyph_index('\u{202E}').map(|g| g.0), Some(GID_INVISIBLE));
    }

    #[test]
    fn same_seed_same_font_and_different_seed_different_font() {
        let set = FontSet::bundled().unwrap();
        let t = set.get(Style::Regular);
        let a = build_cipher(request(t, "abc"), &mut Rng::derived("font", "K")).unwrap();
        let b = build_cipher(request(t, "abc"), &mut Rng::derived("font", "K")).unwrap();
        let c = build_cipher(request(t, "abc"), &mut Rng::derived("font", "J")).unwrap();
        assert_eq!(a.bytes, b.bytes);
        assert_ne!(a.bytes, c.bytes);
    }

    #[test]
    fn reserved_code_points_are_avoided() {
        let set = FontSet::bundled().unwrap();
        let mut reserved: HashSet<u32> = (PUA_START..=PUA_END).collect();
        // Leave exactly enough room for three characters.
        for cp in [0xE001, 0xE002, 0xE003] {
            reserved.remove(&cp);
        }
        let mut req = request(set.get(Style::Regular), "xyz");
        req.reserved = reserved;
        let font = build_cipher(req, &mut Rng::secure()).unwrap();
        let mut used: Vec<u32> = font.alias.values().map(|&c| c as u32).collect();
        used.sort_unstable();
        assert_eq!(used, vec![0xE001, 0xE002, 0xE003]);
    }

    #[test]
    fn outlines_vary_between_builds() {
        let set = FontSet::bundled().unwrap();
        let t = set.get(Style::Regular);
        let a = build_cipher(request(t, "g"), &mut Rng::from_seed([1; 32])).unwrap();
        let b = build_cipher(request(t, "g"), &mut Rng::from_seed([4; 32])).unwrap();
        let fa = ttf_parser::Face::parse(&a.bytes, 0).unwrap();
        let fb = ttf_parser::Face::parse(&b.bytes, 0).unwrap();
        let ba = fa.glyph_bounding_box(ttf_parser::GlyphId(a.glyph_of[&'g'])).unwrap();
        let bb = fb.glyph_bounding_box(ttf_parser::GlyphId(b.glyph_of[&'g'])).unwrap();
        // Close to the template's box (within jitter) but not byte-identical fonts.
        assert!((ba.x_min - bb.x_min).abs() <= 10 && (ba.y_max - bb.y_max).abs() <= 10);
        assert_ne!(a.bytes, b.bytes);
    }
}
