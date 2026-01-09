//! Minimal TrueType writer: glyf/loca outlines plus the tables browsers'
//! font sanitisers (OTS in Chromium/WebView2, Firefox) and PDF readers expect.

use super::{Style, Template};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IPoint {
    pub x: i32,
    pub y: i32,
    pub on: bool,
}

#[derive(Clone)]
pub struct EncodedGlyph {
    pub bytes: Vec<u8>,
    pub x_min: i16,
    pub y_min: i16,
    pub x_max: i16,
    pub y_max: i16,
    pub points: u16,
    pub contours: u16,
    /// A composite glyph that draws another glyph (points/contours are the component's).
    pub composite: bool,
}

impl EncodedGlyph {
    pub fn has_ink(&self) -> bool {
        !self.bytes.is_empty()
    }
}

pub struct FontInfo<'a> {
    pub template: &'a Template,
    pub family: &'a str,
    pub style: Style,
}

const ON_CURVE: u8 = 0x01;
const X_SHORT: u8 = 0x02;
const Y_SHORT: u8 = 0x04;
const REPEAT: u8 = 0x08;
const X_SAME: u8 = 0x10;
const Y_SAME: u8 = 0x20;

struct Buf(Vec<u8>);

impl Buf {
    fn new() -> Self {
        Buf(Vec::new())
    }
    fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn i16(&mut self, v: i16) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn i32(&mut self, v: i32) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn bytes(&mut self, v: &[u8]) -> &mut Self {
        self.0.extend_from_slice(v);
        self
    }
}

fn i16_of(v: i32) -> i16 {
    v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

/// Encode a simple (non-composite) glyph with no hinting instructions.
pub fn encode_glyph(contours: &[Vec<IPoint>]) -> EncodedGlyph {
    let points: Vec<IPoint> = contours.iter().flatten().copied().collect();
    if points.is_empty() {
        return EncodedGlyph { bytes: Vec::new(), x_min: 0, y_min: 0, x_max: 0, y_max: 0, points: 0, contours: 0, composite: false };
    }
    let x_min = points.iter().map(|p| p.x).min().unwrap_or(0);
    let x_max = points.iter().map(|p| p.x).max().unwrap_or(0);
    let y_min = points.iter().map(|p| p.y).min().unwrap_or(0);
    let y_max = points.iter().map(|p| p.y).max().unwrap_or(0);

    let mut flags = Vec::with_capacity(points.len());
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    let delta = |d: i32, short: u8, same: u8, out: &mut Vec<u8>| -> u8 {
        if d == 0 {
            same
        } else if d.abs() < 256 {
            out.push(d.unsigned_abs() as u8);
            short | if d > 0 { same } else { 0 }
        } else {
            out.extend_from_slice(&i16_of(d).to_be_bytes());
            0
        }
    };
    let (mut x, mut y) = (0, 0);
    for p in &points {
        let mut flag = if p.on { ON_CURVE } else { 0 };
        flag |= delta(p.x - x, X_SHORT, X_SAME, &mut xs);
        flag |= delta(p.y - y, Y_SHORT, Y_SAME, &mut ys);
        x = p.x;
        y = p.y;
        flags.push(flag);
    }

    let mut packed = Vec::with_capacity(flags.len());
    let mut i = 0;
    while i < flags.len() {
        let mut run = 1;
        while i + run < flags.len() && flags[i + run] == flags[i] && run < 256 {
            run += 1;
        }
        if run > 1 {
            packed.push(flags[i] | REPEAT);
            packed.push((run - 1) as u8);
        } else {
            packed.push(flags[i]);
        }
        i += run;
    }

    let mut b = Buf::new();
    b.i16(contours.len() as i16).i16(i16_of(x_min)).i16(i16_of(y_min)).i16(i16_of(x_max)).i16(i16_of(y_max));
    let mut end: i32 = -1;
    for contour in contours {
        end += contour.len() as i32;
        b.u16(end as u16);
    }
    b.u16(0); // instructionLength
    b.bytes(&packed).bytes(&xs).bytes(&ys);
    while b.0.len() % 4 != 0 {
        b.u8(0);
    }
    EncodedGlyph {
        bytes: b.0,
        x_min: i16_of(x_min),
        y_min: i16_of(y_min),
        x_max: i16_of(x_max),
        y_max: i16_of(y_max),
        points: points.len() as u16,
        contours: contours.len() as u16,
        composite: false,
    }
}

/// A composite glyph that draws glyph `component` shifted by (`dx`, `dy`).
/// Twenty bytes: it lets many glyph ids share one outline at different offsets.
pub fn encode_composite(component: u16, base: &EncodedGlyph, dx: i16, dy: i16) -> EncodedGlyph {
    let shift = |v: i16, d: i16| i16_of(i32::from(v) + i32::from(d));
    let (x_min, y_min, x_max, y_max) = (shift(base.x_min, dx), shift(base.y_min, dy), shift(base.x_max, dx), shift(base.y_max, dy));
    let mut b = Buf::new();
    b.i16(-1).i16(x_min).i16(y_min).i16(x_max).i16(y_max);
    b.u16(0x0001 | 0x0002); // ARG_1_AND_2_ARE_WORDS | ARGS_ARE_XY_VALUES
    b.u16(component).i16(dx).i16(dy);
    b.u16(0); // pad to 20 bytes
    EncodedGlyph { bytes: b.0, x_min, y_min, x_max, y_max, points: base.points, contours: base.contours, composite: true }
}

fn checksum(bytes: &[u8]) -> u32 {
    bytes.chunks(4).fold(0u32, |sum, chunk| {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

/// Assemble the font. `cmap` must be sorted by code point. Returns the font
/// bytes and the overall bounding box.
pub fn write_font(info: &FontInfo<'_>, glyphs: &[EncodedGlyph], advances: &[u16], cmap: &[(u32, u16)]) -> (Vec<u8>, [i16; 4]) {
    let t = info.template;
    let inked: Vec<&EncodedGlyph> = glyphs.iter().filter(|g| g.has_ink()).collect();
    let x_min = inked.iter().map(|g| g.x_min).min().unwrap_or(0);
    let y_min = inked.iter().map(|g| g.y_min).min().unwrap_or(0);
    let x_max = inked.iter().map(|g| g.x_max).max().unwrap_or(0);
    let y_max = inked.iter().map(|g| g.y_max).max().unwrap_or(0);
    let num_glyphs = glyphs.len() as u16;

    // glyf + loca (long offsets)
    let mut glyf = Buf::new();
    let mut loca = Buf::new();
    for g in glyphs {
        loca.u32(glyf.0.len() as u32);
        glyf.bytes(&g.bytes);
    }
    loca.u32(glyf.0.len() as u32);

    // hmtx: one full metric per glyph
    let mut hmtx = Buf::new();
    for (g, &adv) in glyphs.iter().zip(advances) {
        hmtx.u16(adv).i16(if g.has_ink() { g.x_min } else { 0 });
    }

    let mac_style = u16::from(info.style.is_bold()) | (u16::from(info.style.is_italic()) << 1);
    let mut head = Buf::new();
    head.u32(0x0001_0000) // version
        .u32(0x0001_0000) // fontRevision
        .u32(0) // checkSumAdjustment, patched below
        .u32(0x5F0F_3CF5) // magic
        .u16(0x0009) // flags: baseline at y=0, integer ppem
        .u16(t.units_per_em)
        .bytes(&[0; 16]) // created, modified
        .i16(x_min)
        .i16(y_min)
        .i16(x_max)
        .i16(y_max)
        .u16(mac_style)
        .u16(8) // lowestRecPPEM
        .i16(2) // fontDirectionHint
        .i16(1) // indexToLocFormat: long
        .i16(0); // glyphDataFormat

    let advance_max = advances.iter().copied().max().unwrap_or(0);
    let min_lsb = inked.iter().map(|g| g.x_min).min().unwrap_or(0);
    let min_rsb = glyphs
        .iter()
        .zip(advances)
        .filter(|(g, _)| g.has_ink())
        .map(|(g, &a)| i16_of(i32::from(a) - i32::from(g.x_max)))
        .min()
        .unwrap_or(0);
    let mut hhea = Buf::new();
    hhea.u32(0x0001_0000)
        .i16(t.ascender)
        .i16(t.descender)
        .i16(t.line_gap)
        .u16(advance_max)
        .i16(min_lsb)
        .i16(min_rsb)
        .i16(x_max)
        .i16(1) // caretSlopeRise
        .i16(0) // caretSlopeRun
        .i16(0) // caretOffset
        .bytes(&[0; 8])
        .i16(0) // metricDataFormat
        .u16(num_glyphs);

    let simple = || glyphs.iter().filter(|g| !g.composite);
    let max_points = simple().map(|g| g.points).max().unwrap_or(0);
    let max_contours = simple().map(|g| g.contours).max().unwrap_or(0);
    let composites = glyphs.iter().any(|g| g.composite);
    let (composite_points, composite_contours, component_elements) =
        if composites { (max_points, max_contours, 1) } else { (0, 0, 0) };
    let mut maxp = Buf::new();
    maxp.u32(0x0001_0000)
        .u16(num_glyphs)
        .u16(max_points)
        .u16(max_contours)
        .u16(composite_points) // maxCompositePoints
        .u16(composite_contours) // maxCompositeContours
        .u16(2) // maxZones
        .u16(0) // maxTwilightPoints
        .u16(0) // maxStorage
        .u16(0) // maxFunctionDefs
        .u16(0) // maxInstructionDefs
        .u16(0) // maxStackElements
        .u16(0) // maxSizeOfInstructions
        .u16(component_elements) // maxComponentElements
        .u16(component_elements); // maxComponentDepth

    let upem = i32::from(t.units_per_em);
    let scaled = |f: f32| i16_of((upem as f32 * f).round() as i32);
    let nonzero: Vec<u32> = advances.iter().filter(|&&a| a > 0).map(|&a| u32::from(a)).collect();
    let avg_width = if nonzero.is_empty() { 0 } else { nonzero.iter().sum::<u32>() / nonzero.len() as u32 };
    let fs_selection: u16 = match info.style {
        Style::Regular => 0x0040,
        Style::Bold => 0x0020,
        Style::Italic => 0x0001,
        Style::BoldItalic => 0x0021,
    };
    let first_char = cmap.first().map(|c| c.0).unwrap_or(0x20).min(0xFFFF) as u16;
    let last_char = cmap.last().map(|c| c.0).unwrap_or(0x20).min(0xFFFF) as u16;
    let mut os2 = Buf::new();
    os2.u16(4) // version
        .i16(i16_of(avg_width as i32))
        .u16(if info.style.is_bold() { 700 } else { t.weight.clamp(100, 900) })
        .u16(5) // usWidthClass: normal
        .u16(t.fs_type)
        .i16(scaled(0.65)) // ySubscriptXSize
        .i16(scaled(0.6)) // ySubscriptYSize
        .i16(0)
        .i16(scaled(0.075))
        .i16(scaled(0.65)) // ySuperscriptXSize
        .i16(scaled(0.6))
        .i16(0)
        .i16(scaled(0.35))
        .i16(t.underline_thickness) // yStrikeoutSize
        .i16(i16_of(i32::from(t.x_height) / 2 + i32::from(t.underline_thickness)))
        .i16(0) // sFamilyClass
        .bytes(&[0; 10]) // panose
        .u32(0x8000_0007) // ulUnicodeRange1: Basic Latin, Latin-1, Latin Ext-A, General Punctuation
        .u32(1 << 28) // ulUnicodeRange2: Private Use Area
        .u32(0)
        .u32(0)
        .bytes(b"UNCP")
        .u16(fs_selection)
        .u16(first_char)
        .u16(last_char)
        .i16(t.ascender)
        .i16(t.descender)
        .i16(t.line_gap)
        .u16(i16_of(i32::from(t.ascender).max(i32::from(y_max))) as u16)
        .u16(i16_of((-i32::from(t.descender)).max(-i32::from(y_min))) as u16)
        .u32(0x0000_0003) // ulCodePageRange1: Latin 1, Latin 2
        .u32(0)
        .i16(t.x_height)
        .i16(t.cap_height)
        .u16(0) // usDefaultChar
        .u16(0x20) // usBreakChar
        .u16(0); // usMaxContext

    let mut post = Buf::new();
    post.u32(0x0003_0000)
        .i32((t.italic_angle * 65536.0).round() as i32)
        .i16(t.underline_position)
        .i16(t.underline_thickness)
        .u32(u32::from(t.monospace))
        .bytes(&[0; 16]);

    let tables: [(&[u8; 4], Vec<u8>); 10] = [
        (b"OS/2", os2.0),
        (b"cmap", write_cmap(cmap)),
        (b"glyf", glyf.0),
        (b"head", head.0),
        (b"hhea", hhea.0),
        (b"hmtx", hmtx.0),
        (b"loca", loca.0),
        (b"maxp", maxp.0),
        (b"name", write_name(info)),
        (b"post", post.0),
    ];
    (write_sfnt(&tables), [x_min, y_min, x_max, y_max])
}

/// A format 4 subtable, referenced from both the Unicode (0,3) and Windows (3,1) records.
fn write_cmap(pairs: &[(u32, u16)]) -> Vec<u8> {
    struct Run {
        start: u16,
        end: u16,
        gid: u16,
    }
    let mut runs: Vec<Run> = Vec::new();
    for &(cp, gid) in pairs.iter().filter(|(cp, _)| *cp < 0xFFFF) {
        let cp = cp as u16;
        match runs.last_mut() {
            Some(run) if run.end + 1 == cp && run.gid.wrapping_add(cp - run.start) == gid => run.end = cp,
            _ => runs.push(Run { start: cp, end: cp, gid }),
        }
    }
    runs.push(Run { start: 0xFFFF, end: 0xFFFF, gid: 0 });

    let seg_count = runs.len() as u16;
    // Largest power of two not above seg_count.
    let pow = 1u16 << (15 - seg_count.leading_zeros());
    let search_range = pow * 2;
    let entry_selector = pow.trailing_zeros() as u16;
    let range_shift = seg_count * 2 - search_range;
    let length = 16 + seg_count * 8;

    let mut b = Buf::new();
    b.u16(0).u16(2); // version, numTables
    b.u16(0).u16(3).u32(20); // Unicode BMP
    b.u16(3).u16(1).u32(20); // Windows Unicode BMP
    b.u16(4).u16(length).u16(0).u16(seg_count * 2).u16(search_range).u16(entry_selector).u16(range_shift);
    for r in &runs {
        b.u16(r.end);
    }
    b.u16(0); // reservedPad
    for r in &runs {
        b.u16(r.start);
    }
    for r in &runs {
        // idDelta: glyph = (code + delta) mod 65536. The final segment maps 0xFFFF to glyph 0.
        let delta = if r.start == 0xFFFF { 1 } else { r.gid.wrapping_sub(r.start) };
        b.u16(delta);
    }
    for _ in &runs {
        b.u16(0); // idRangeOffset
    }
    b.0
}

fn write_name(info: &FontInfo<'_>) -> Vec<u8> {
    let full = match info.style {
        Style::Regular => info.family.to_string(),
        style => format!("{} {}", info.family, style.subfamily()),
    };
    let records: [(u16, String); 6] = [
        (1, info.family.to_string()),
        (2, info.style.subfamily().to_string()),
        (3, format!("UnCapture: {}", info.family)),
        (4, full),
        (5, "Version 1.000".to_string()),
        (6, info.family.chars().filter(|c| c.is_ascii_alphanumeric()).take(63).collect()),
    ];
    let encoded: Vec<Vec<u8>> =
        records.iter().map(|(_, s)| s.encode_utf16().flat_map(|u| u.to_be_bytes()).collect()).collect();

    let mut b = Buf::new();
    b.u16(0).u16(records.len() as u16).u16(6 + 12 * records.len() as u16);
    let mut offset = 0u16;
    for ((id, _), bytes) in records.iter().zip(&encoded) {
        b.u16(3).u16(1).u16(0x0409).u16(*id).u16(bytes.len() as u16).u16(offset);
        offset += bytes.len() as u16;
    }
    for bytes in &encoded {
        b.bytes(bytes);
    }
    b.0
}

/// Tables must be passed sorted by tag.
fn write_sfnt(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    debug_assert!(tables.windows(2).all(|w| w[0].0 < w[1].0), "tables must be sorted by tag");
    let n = tables.len() as u16;
    let pow = 1u16 << (15 - n.leading_zeros());
    let search_range = pow * 16;

    let mut font = Buf::new();
    font.u32(0x0001_0000).u16(n).u16(search_range).u16(pow.trailing_zeros() as u16).u16(n * 16 - search_range);

    let mut offset = 12 + 16 * tables.len() as u32;
    let mut head_offset = 0;
    for (tag, data) in tables {
        if *tag == b"head" {
            head_offset = offset as usize;
        }
        font.bytes(*tag).u32(checksum(data)).u32(offset).u32(data.len() as u32);
        offset += (data.len() as u32 + 3) & !3;
    }
    for (_, data) in tables {
        font.bytes(data);
        while font.0.len() % 4 != 0 {
            font.u8(0);
        }
    }
    let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&font.0));
    font.0[head_offset + 8..head_offset + 12].copy_from_slice(&adjustment.to_be_bytes());
    font.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_round_trip_through_ttf_parser_flags() {
        let square = vec![vec![
            IPoint { x: 0, y: 0, on: true },
            IPoint { x: 0, y: 700, on: true },
            IPoint { x: 300, y: 1000, on: false },
            IPoint { x: 600, y: 700, on: true },
            IPoint { x: 600, y: -300, on: true },
        ]];
        let g = encode_glyph(&square);
        assert_eq!((g.x_min, g.y_min, g.x_max, g.y_max), (0, -300, 600, 1000));
        assert_eq!(g.points, 5);
        assert_eq!(g.bytes.len() % 4, 0);
    }

    #[test]
    fn checksum_pads_last_word() {
        assert_eq!(checksum(&[0, 0, 0, 1]), 1);
        assert_eq!(checksum(&[1]), 0x0100_0000);
    }
}
