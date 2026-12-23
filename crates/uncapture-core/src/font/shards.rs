//! Mask v2, "Shards": every character is drawn by two or three code points
//! whose glyphs are meaningless fragments of the letter.
//!
//! Each character's outline is cut along a few random lines (vertical,
//! horizontal, diagonal; two- or three-way) into overlapping shards. Cuts are
//! exact: quadratic segments are split where they cross the line, so the
//! shards of one pattern redraw the original letter, and neighbouring shards
//! overlap by about 5% of the em so antialiasing never shows a seam.
//!
//! One shard per occurrence carries the character's advance; the others have
//! zero advance and are positioned by composite-glyph offsets (before the
//! carrier at offset 0, after it at minus the advance). Every occurrence picks a
//! random pattern, shard order, carrier and homophone, so the same letter is a
//! different code sequence every time and no single code point stands for a
//! letter. Per-glyph lookup (what font anti-scraping decoders and "lying font"
//! checks do) stops working; rendering the text and reading it does not.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::cipher::{GID_INVISIBLE, GID_SPACE, INVISIBLE, PUA_END, PUA_START};
use super::outline::Point;
use super::sfnt::{self, EncodedGlyph, FontInfo, IPoint};
use super::{Glyph, Style, Template};
use crate::{Error, Result, Rng};

const PRE: u8 = 0;
const CARRIER: u8 = 1;
const POST: u8 = 2;

/// Shard overlap on each side of a cut, as a fraction of the em
/// (2 × 0.048 em is at least one pixel down to about 10 px text).
const MARGIN_EM: f64 = 0.048;
/// Cut patterns prepared per character (each occurrence picks one).
pub const DEFAULT_PATTERNS: usize = 2;
/// Code points per (shard, role) in one-off fonts.
pub const DEFAULT_HOMOPHONES: u8 = 3;

/// One composite glyph: a shard drawn in a role, with a homophone number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key {
    shape: u32,
    role: u8,
    h: u8,
}

struct Shape {
    glyph: EncodedGlyph,
    /// Advance of the character this shard belongs to.
    advance: u16,
}

/// Collects the characters and occurrences a font must carry, then builds it.
pub struct ShardPlanner<'a> {
    template: &'a Template,
    margin: f64,
    patterns_per_char: usize,
    homophones: u8,
    shapes: Vec<Shape>,
    patterns: HashMap<char, Vec<Vec<u32>>>,
    used: BTreeSet<Key>,
    blanks: bool,
}

impl<'a> ShardPlanner<'a> {
    pub fn new(template: &'a Template, patterns_per_char: usize, homophones: u8) -> Self {
        Self {
            template,
            margin: f64::from(template.units_per_em) * MARGIN_EM,
            patterns_per_char: patterns_per_char.max(1),
            homophones: homophones.max(1),
            shapes: Vec::new(),
            patterns: HashMap::new(),
            used: BTreeSet::new(),
            blanks: false,
        }
    }

    /// Also carry blank glyphs: one with no advance, and one per carrier advance
    /// the text uses. Time split (see [`crate::web::split_frames`]) draws them in
    /// place of the shards a frame leaves out, so every frame lays out identically.
    pub fn with_blanks(mut self) -> Self {
        self.blanks = true;
        self
    }

    fn prepare(&mut self, c: char, rng: &mut Rng) -> bool {
        if self.patterns.contains_key(&c) {
            return true;
        }
        let Some(glyph) = self.template.glyph(c) else { return false };
        let pieces = cut_patterns(glyph, self.margin, self.patterns_per_char, rng);
        let mut patterns = Vec::with_capacity(pieces.len());
        for pattern in pieces {
            let ids = pattern
                .into_iter()
                .map(|contours| {
                    self.shapes.push(Shape { glyph: sfnt::encode_glyph(&contours), advance: glyph.advance });
                    (self.shapes.len() - 1) as u32
                })
                .collect();
            patterns.push(ids);
        }
        self.patterns.insert(c, patterns);
        true
    }

    /// Plan one occurrence of `c`: the keys to draw, in order. `None` if the template can't draw `c`.
    pub fn plan(&mut self, c: char, rng: &mut Rng) -> Option<Vec<Key>> {
        if !self.prepare(c, rng) {
            return None;
        }
        let keys = plan_keys(&self.patterns[&c], self.homophones, rng);
        self.used.extend(keys.iter().copied());
        Some(keys)
    }

    /// Carry every shard of `c` in every role (for reusable keyed fonts).
    pub fn include_all(&mut self, c: char, rng: &mut Rng) -> bool {
        if !self.prepare(c, rng) {
            return false;
        }
        let homophones = self.homophones;
        for pattern in &self.patterns[&c] {
            for &shape in pattern {
                for role in [PRE, CARRIER, POST] {
                    for h in 0..homophones {
                        self.used.insert(Key { shape, role, h });
                    }
                }
            }
        }
        true
    }

    pub fn is_empty(&self) -> bool {
        self.used.is_empty()
    }

    /// Write the font. `deterministic` (keyed fonts) fails instead of moving
    /// the private-use range when it clashes with `reserved`.
    pub fn build(mut self, family: String, style: Style, reserved: &HashSet<u32>, deterministic: bool, rng: &mut Rng) -> Result<ShardFont> {
        let template = self.template;
        // Blank glyphs for time split: no advance, plus every carrier advance in use.
        let blank_advances: Vec<u16> = if self.blanks {
            let mut set: BTreeSet<u16> =
                self.used.iter().filter(|k| k.role == CARRIER).map(|k| self.shapes[k.shape as usize].advance).collect();
            set.insert(0);
            set.into_iter().collect()
        } else {
            Vec::new()
        };
        let capacity = ((PUA_END - PUA_START + 1) as usize - reserved.len().min(6400)).saturating_sub(blank_advances.len());
        if self.used.len() > capacity {
            // Too many different characters for three homophones each: keep one.
            self.used = self.used.iter().map(|k| Key { h: 0, ..*k }).collect();
            self.homophones = 1;
        }
        if self.used.is_empty() {
            return Err(Error::Input("None of these characters can be drawn by the cipher font.".into()));
        }
        if self.used.len() > capacity {
            return Err(Error::Input("The text uses too many different characters to obscure in one font.".into()));
        }

        let mut bases: Vec<u32> = self.used.iter().map(|k| k.shape).collect::<BTreeSet<_>>().into_iter().collect();
        rng.shuffle(&mut bases);
        let mut keys: Vec<Key> = self.used.iter().copied().collect();
        rng.shuffle(&mut keys);

        let mut glyphs: Vec<EncodedGlyph> = Vec::with_capacity(3 + bases.len() + keys.len());
        let mut advances: Vec<u16> = Vec::with_capacity(glyphs.capacity());
        glyphs.push(sfnt::encode_glyph(&to_int(&template.notdef.contours)));
        advances.push(template.notdef.advance);
        glyphs.push(sfnt::encode_glyph(&[]));
        advances.push(template.space_advance);
        glyphs.push(sfnt::encode_glyph(&[]));
        advances.push(0);

        let mut base_gid: HashMap<u32, u16> = HashMap::with_capacity(bases.len());
        for &shape in &bases {
            base_gid.insert(shape, gid(glyphs.len())?);
            glyphs.push(self.shapes[shape as usize].glyph.clone());
            advances.push(0);
        }

        let start = pick_range(keys.len() + blank_advances.len(), reserved, deterministic, rng)?;
        let first = glyphs.len();
        let mut key_gid: HashMap<Key, u16> = HashMap::with_capacity(keys.len());
        let mut alias_of_gid: Vec<Option<char>> = vec![None; first];
        let mut cmap: Vec<(u32, u16)> = vec![(0x20, GID_SPACE), (0xA0, GID_SPACE)];
        cmap.extend(INVISIBLE.iter().map(|&cp| (cp, GID_INVISIBLE)));
        for (i, key) in keys.iter().enumerate() {
            let shape = &self.shapes[key.shape as usize];
            let dx = if key.role == POST { -i16::try_from(shape.advance).unwrap_or(i16::MAX) } else { 0 };
            glyphs.push(sfnt::encode_composite(base_gid[&key.shape], &shape.glyph, dx, 0));
            advances.push(if key.role == CARRIER { shape.advance } else { 0 });
            let id = gid(first + i)?;
            let cp = start + i as u32;
            key_gid.insert(*key, id);
            alias_of_gid.push(char::from_u32(cp));
            cmap.push((cp, id));
        }
        for (j, &advance) in blank_advances.iter().enumerate() {
            let id = gid(glyphs.len())?;
            glyphs.push(sfnt::encode_glyph(&[]));
            advances.push(advance);
            let cp = start + (keys.len() + j) as u32;
            alias_of_gid.push(char::from_u32(cp));
            cmap.push((cp, id));
        }
        cmap.sort_unstable();

        let info = FontInfo { template, family: &family, style };
        let (bytes, bbox) = sfnt::write_font(&info, &glyphs, &advances, &cmap);
        let char_advance = self.patterns.keys().filter_map(|&c| template.glyph(c).map(|g| (c, g.advance))).collect();
        Ok(ShardFont {
            family,
            style,
            bytes,
            units_per_em: template.units_per_em,
            ascender: template.ascender,
            descender: template.descender,
            cap_height: template.cap_height,
            italic_angle: template.italic_angle,
            bbox,
            advances,
            alias_of_gid,
            key_gid,
            patterns: self.patterns,
            homophones: self.homophones,
            char_advance,
        })
    }
}

fn gid(index: usize) -> Result<u16> {
    u16::try_from(index).map_err(|_| Error::Font("too many glyphs".into()))
}

fn plan_keys(patterns: &[Vec<u32>], homophones: u8, rng: &mut Rng) -> Vec<Key> {
    let mut order = rng.pick(patterns).clone();
    rng.shuffle(&mut order);
    let carrier = rng.index(order.len());
    order
        .into_iter()
        .enumerate()
        .map(|(i, shape)| Key {
            shape,
            role: match i.cmp(&carrier) {
                std::cmp::Ordering::Less => PRE,
                std::cmp::Ordering::Equal => CARRIER,
                std::cmp::Ordering::Greater => POST,
            },
            h: rng.below(u32::from(homophones)) as u8,
        })
        .collect()
}

/// A contiguous private-use range of `count` code points that avoids `reserved`.
fn pick_range(count: usize, reserved: &HashSet<u32>, deterministic: bool, rng: &mut Rng) -> Result<u32> {
    let count = count as u32;
    let span = (PUA_END - PUA_START + 1).checked_sub(count).ok_or_else(|| Error::Input("Too many glyphs for the private-use area.".into()))?;
    let clashes = |start: u32| reserved.iter().any(|&cp| cp >= start && cp < start + count);
    let first = PUA_START + rng.below(span + 1);
    if !clashes(first) {
        return Ok(first);
    }
    if deterministic {
        return Err(Error::Input(
            "The text contains private-use characters that clash with this font key. Turn the key off to obscure it.".into(),
        ));
    }
    for _ in 0..64 {
        let candidate = PUA_START + rng.below(span + 1);
        if !clashes(candidate) {
            return Ok(candidate);
        }
    }
    (PUA_START..=PUA_START + span)
        .find(|&s| !clashes(s))
        .ok_or_else(|| Error::Input("The text uses too many private-use characters to obscure.".into()))
}

/// A built Shards font.
pub struct ShardFont {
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
    /// Advance width per glyph id (zero for every shard but carriers).
    pub advances: Vec<u16>,
    /// Private-use alias per glyph id, where there is one.
    pub alias_of_gid: Vec<Option<char>>,
    key_gid: HashMap<Key, u16>,
    patterns: HashMap<char, Vec<Vec<u32>>>,
    homophones: u8,
    char_advance: HashMap<char, u16>,
}

impl ShardFont {
    pub fn glyph_count(&self) -> usize {
        self.advances.len()
    }

    /// Characters the font can draw.
    pub fn char_count(&self) -> usize {
        self.patterns.len()
    }

    pub fn supports(&self, c: char) -> bool {
        self.patterns.contains_key(&c)
    }

    /// Advance of a character in font units.
    pub fn char_advance(&self, c: char) -> Option<u16> {
        self.char_advance.get(&c).copied()
    }

    /// Glyph ids for planned keys. Falls back to the first homophone when the
    /// font had to drop homophones to fit.
    pub fn gids(&self, keys: &[Key]) -> Vec<u16> {
        keys.iter()
            .filter_map(|k| self.key_gid.get(k).or_else(|| self.key_gid.get(&Key { h: 0, ..*k })).copied())
            .collect()
    }

    /// The private-use text for planned keys.
    pub fn text(&self, keys: &[Key]) -> String {
        self.gids(keys).into_iter().filter_map(|g| self.alias_of_gid[g as usize]).collect()
    }

    /// Plan a fresh occurrence of `c` in a font that carries every key for it
    /// (keyed fonts). `None` if the font can't draw `c`.
    pub fn plan(&self, c: char, rng: &mut Rng) -> Option<Vec<Key>> {
        let patterns = self.patterns.get(&c)?;
        Some(plan_keys(patterns, self.homophones, rng))
    }
}

/// Cut patterns per character in reusable keyed fonts, which carry every
/// character up front: one keeps the hosted file near the size of a v0.1 font,
/// while shard order, carrier and role still vary per occurrence.
pub const KEYED_PATTERNS: usize = 1;

/// Build a reusable font carrying every character in `chars`, deterministically from `rng`.
pub fn build_full(template: &Template, chars: impl IntoIterator<Item = char>, family: String, style: Style, rng: &mut Rng) -> Result<ShardFont> {
    let mut planner = ShardPlanner::new(template, KEYED_PATTERNS, 1);
    for c in chars {
        planner.include_all(c, rng);
    }
    planner.build(family, style, &HashSet::new(), true, rng)
}

// ---------------------------------------------------------------------------
// Geometry: exact half-plane clipping of quadratic contours.

#[derive(Clone, Copy, Debug, PartialEq)]
struct P {
    x: f64,
    y: f64,
}

#[derive(Clone, Copy, Debug)]
enum Seg {
    Line(P, P),
    Quad(P, P, P),
}

fn lerp(a: P, b: P, t: f64) -> P {
    P { x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t }
}

fn cross(a: P, b: P) -> f64 {
    a.x * b.y - b.x * a.y
}

impl Seg {
    fn start(self) -> P {
        match self {
            Seg::Line(a, _) | Seg::Quad(a, _, _) => a,
        }
    }
    fn end(self) -> P {
        match self {
            Seg::Line(_, b) | Seg::Quad(_, _, b) => b,
        }
    }
    fn at(self, t: f64) -> P {
        match self {
            Seg::Line(a, b) => lerp(a, b, t),
            Seg::Quad(a, c, b) => lerp(lerp(a, c, t), lerp(c, b, t), t),
        }
    }
    fn split(self, t: f64) -> (Seg, Seg) {
        match self {
            Seg::Line(a, b) => {
                let m = lerp(a, b, t);
                (Seg::Line(a, m), Seg::Line(m, b))
            }
            Seg::Quad(a, c, b) => {
                let (l, r) = (lerp(a, c, t), lerp(c, b, t));
                let m = lerp(l, r, t);
                (Seg::Quad(a, l, m), Seg::Quad(m, r, b))
            }
        }
    }
    /// Signed area contribution (exact for quadratics).
    fn area(self) -> f64 {
        match self {
            Seg::Line(a, b) => cross(a, b) / 2.0,
            Seg::Quad(a, c, b) => (2.0 * cross(a, c) + 2.0 * cross(c, b) + cross(a, b)) / 6.0,
        }
    }
}

/// A TrueType contour (starts on-curve, no two off-curve points in a row) as segments.
fn segments(contour: &[Point]) -> Vec<Seg> {
    let n = contour.len();
    let p = |i: usize| P { x: f64::from(contour[i % n].x), y: f64::from(contour[i % n].y) };
    let mut out = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        if contour[(i + 1) % n].on {
            out.push(Seg::Line(p(i), p(i + 1)));
            i += 1;
        } else {
            out.push(Seg::Quad(p(i), p(i + 1), p(i + 2)));
            i += 2;
        }
    }
    out
}

fn area(segs: &[Seg]) -> f64 {
    segs.iter().map(|s| s.area()).sum()
}

/// Half-plane `n·p <= d`.
#[derive(Clone, Copy)]
struct Plane {
    n: P,
    d: f64,
}

impl Plane {
    fn eval(self, p: P) -> f64 {
        self.n.x * p.x + self.n.y * p.y - self.d
    }

    /// Parameters in (0, 1) where `seg` crosses the plane's edge.
    fn crossings(self, seg: Seg) -> Vec<f64> {
        let mut roots = Vec::with_capacity(2);
        match seg {
            Seg::Line(a, b) => {
                let (s0, s1) = (self.eval(a), self.eval(b));
                if (s0 < 0.0 && s1 > 0.0) || (s0 > 0.0 && s1 < 0.0) {
                    roots.push(s0 / (s0 - s1));
                }
            }
            Seg::Quad(a, c, b) => {
                let (s0, sc, s1) = (self.eval(a), self.eval(c), self.eval(b));
                let qa = s0 - 2.0 * sc + s1;
                let qb = 2.0 * (sc - s0);
                if qa.abs() < 1e-12 {
                    if qb.abs() > 1e-12 {
                        roots.push(-s0 / qb);
                    }
                } else {
                    let disc = qb * qb - 4.0 * qa * s0;
                    if disc >= 0.0 {
                        let r = disc.sqrt();
                        roots.push((-qb - r) / (2.0 * qa));
                        roots.push((-qb + r) / (2.0 * qa));
                    }
                }
            }
        }
        roots.retain(|&t| t > 1e-7 && t < 1.0 - 1e-7);
        roots.sort_by(f64::total_cmp);
        roots
    }

    /// Keep the part of a glyph (closed contours) inside the plane.
    ///
    /// Clipping leaves open runs that start and end on the plane's edge. They are
    /// joined along the edge only where there is ink: going along it, each run end
    /// is paired with the nearest free run start, like matching brackets. Closing
    /// each contour on its own instead would lay a zero-width line across the hole
    /// of an "o" or between the legs of an "n", which some renderers draw as a hairline.
    fn clip(self, contours: &[Vec<Seg>]) -> Vec<Vec<Seg>> {
        let mut out: Vec<Vec<Seg>> = Vec::with_capacity(contours.len());
        let mut runs: Vec<Vec<Seg>> = Vec::new();
        for segs in contours {
            let mut pieces = Vec::with_capacity(segs.len() + 4);
            for &seg in segs {
                let mut rest = seg;
                let mut prev = 0.0;
                for t in self.crossings(seg) {
                    let (left, right) = rest.split((t - prev) / (1.0 - prev));
                    pieces.push(left);
                    rest = right;
                    prev = t;
                }
                pieces.push(rest);
            }
            let inside: Vec<bool> = pieces.iter().map(|p| self.eval(p.at(0.5)) <= 1e-6).collect();
            let Some(outside) = inside.iter().position(|&i| !i) else {
                out.push(pieces);
                continue;
            };
            // Start just after a piece that is outside, so no run wraps around.
            let mut open = false;
            for k in (outside + 1..=outside + pieces.len()).map(|k| k % pieces.len()) {
                if inside[k] {
                    if !open {
                        runs.push(Vec::new());
                    }
                    runs.last_mut().expect("just opened").push(pieces[k]);
                }
                open = inside[k];
            }
        }

        // Where the runs meet the edge, in order along it: (position, is an end, run).
        let along = |p: P| self.n.x * p.y - self.n.y * p.x;
        let mut meets: Vec<(f64, bool, usize)> = runs
            .iter()
            .enumerate()
            .flat_map(|(i, r)| [(along(r[0].start()), false, i), (along(r[r.len() - 1].end()), true, i)])
            .collect();
        meets.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut next = vec![0usize; runs.len()];
        let mut waiting: Vec<(bool, usize)> = Vec::new();
        for (_, is_end, run) in meets {
            match waiting.last() {
                Some(&(other_is_end, other)) if other_is_end != is_end => {
                    waiting.pop();
                    if is_end { next[run] = other } else { next[other] = run }
                }
                _ => waiting.push((is_end, run)),
            }
        }

        let same = |a: P, b: P| (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6;
        let mut done = vec![false; runs.len()];
        for first in 0..runs.len() {
            let mut contour: Vec<Seg> = Vec::new();
            let mut i = first;
            while !done[i] {
                done[i] = true;
                contour.extend_from_slice(&runs[i]);
                let (from, to) = (runs[i][runs[i].len() - 1].end(), runs[next[i]][0].start());
                if !same(from, to) {
                    contour.push(Seg::Line(from, to));
                }
                i = next[i];
            }
            if !contour.is_empty() {
                out.push(contour);
            }
        }
        out
    }
}

fn clamp16(v: f64) -> i32 {
    (v.round() as i32).clamp(i32::from(i16::MIN), i32::from(i16::MAX))
}

fn to_ipoints(segs: &[Seg]) -> Vec<IPoint> {
    let mut pts: Vec<IPoint> = Vec::with_capacity(segs.len() * 2);
    let mut push = |p: P, on: bool| {
        let q = IPoint { x: clamp16(p.x), y: clamp16(p.y), on };
        if on {
            if let Some(last) = pts.last() {
                if last.on && last.x == q.x && last.y == q.y {
                    return;
                }
            }
        }
        pts.push(q);
    };
    for seg in segs {
        match *seg {
            Seg::Line(a, _) => push(a, true),
            Seg::Quad(a, c, _) => {
                push(a, true);
                push(c, false);
            }
        }
    }
    while pts.len() > 1 {
        let (first, last) = (pts[0], pts[pts.len() - 1]);
        if first.on && last.on && first.x == last.x && first.y == last.y {
            pts.pop();
        } else {
            break;
        }
    }
    pts
}

fn to_int(contours: &[Vec<Point>]) -> Vec<Vec<IPoint>> {
    contours
        .iter()
        .map(|c| c.iter().map(|p| IPoint { x: clamp16(f64::from(p.x)), y: clamp16(f64::from(p.y)), on: p.on }).collect())
        .collect()
}

#[derive(Clone, Copy)]
enum Cut {
    Two(f64),
    Three(f64, f64),
}

/// The shards for one region (an intersection of half-planes), and their net ink area.
fn shard(contours: &[Vec<Seg>], region: &[Plane]) -> (ShardOutline, f64) {
    let mut out = Vec::new();
    let mut net = 0.0;
    let cut = region.iter().fold(contours.to_vec(), |cut, plane| plane.clip(&cut));
    for cut in cut {
        let a = area(&cut);
        if a.abs() < 1.0 {
            continue;
        }
        let points = to_ipoints(&cut);
        if points.len() < 3 {
            continue;
        }
        net += a;
        out.push(points);
    }
    (out, net.abs())
}

/// One shard: the contours of one fragment of a letter.
type ShardOutline = Vec<Vec<IPoint>>;
/// One way of cutting a letter: its two or three shards.
type Pattern = Vec<ShardOutline>;

/// Up to `count` cut patterns for a glyph.
fn cut_patterns(glyph: &Glyph, margin: f64, count: usize, rng: &mut Rng) -> Vec<Pattern> {
    let contours: Vec<Vec<Seg>> = glyph.contours.iter().filter(|c| c.len() >= 2).map(|c| segments(c)).collect();
    let whole: f64 = contours.iter().map(|s| area(s)).sum::<f64>().abs();
    let mut found = Vec::new();
    if whole >= 1.0 {
        for attempt in 0..40 {
            if found.len() >= count {
                break;
            }
            let three = attempt % 3 == 2;
            let angle = match rng.below(3) {
                0 => 0.0,
                1 => 90.0,
                _ => {
                    let a = f64::from(rng.between(30, 60));
                    if rng.chance(50) { a } else { a + 90.0 }
                }
            }
            .to_radians();
            let n = P { x: angle.cos(), y: angle.sin() };
            let neg = P { x: -n.x, y: -n.y };
            let (lo, hi) = contours
                .iter()
                .flatten()
                .flat_map(|s| match *s {
                    Seg::Line(a, b) => [a, b, b],
                    Seg::Quad(a, c, b) => [a, c, b],
                })
                .map(|p| n.x * p.x + n.y * p.y)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
            let span = hi - lo;
            let at = |lo_pct: i32, hi_pct: i32, rng: &mut Rng| lo + span * f64::from(rng.between(lo_pct, hi_pct)) / 100.0 + 0.37;
            let cut = if three { Cut::Three(at(28, 38, rng), at(62, 72, rng)) } else { Cut::Two(at(38, 62, rng)) };
            let regions: Vec<Vec<Plane>> = match cut {
                Cut::Two(c) => vec![vec![Plane { n, d: c + margin }], vec![Plane { n: neg, d: -(c - margin) }]],
                Cut::Three(c1, c2) => vec![
                    vec![Plane { n, d: c1 + margin }],
                    vec![Plane { n: neg, d: -(c1 - margin) }, Plane { n, d: c2 + margin }],
                    vec![Plane { n: neg, d: -(c2 - margin) }],
                ],
            };
            let minimum = whole * if three { 0.06 } else { 0.10 };
            let pieces: Vec<(ShardOutline, f64)> = regions.iter().map(|r| shard(&contours, r)).collect();
            if pieces.iter().all(|(c, a)| !c.is_empty() && *a >= minimum) {
                found.push(pieces.into_iter().map(|(c, _)| c).collect());
            }
        }
    }
    if found.is_empty() {
        // Tiny or unusual glyphs: draw whole, still behind a private-use code point.
        found.push(vec![to_int(&glyph.contours)]);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::FontSet;

    fn square(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Point> {
        let on = |x, y| Point { x, y, on: true };
        vec![on(x0, y0), on(x0, y1), on(x1, y1), on(x1, y0)]
    }

    fn total(contours: &[Vec<Seg>]) -> f64 {
        contours.iter().map(|c| area(c)).sum()
    }

    /// How much of the edge the clipped contours run along, counting every pass.
    fn along_edge(contours: &[Vec<Seg>], plane: Plane) -> f64 {
        contours
            .iter()
            .flatten()
            .filter(|s| [0.0, 0.5, 1.0].iter().all(|&t| plane.eval(s.at(t)).abs() < 1e-6))
            .map(|s| (s.end().x - s.start().x).hypot(s.end().y - s.start().y))
            .sum()
    }

    #[test]
    fn cuts_never_bridge_holes_or_gaps() {
        let across = Plane { n: P { x: 0.0, y: 1.0 }, d: 50.0 };
        // A ring: 100 wide with a 60-wide hole (drawn the other way round).
        let mut hole = square(20.0, 20.0, 80.0, 80.0);
        hole.reverse();
        let ring = [segments(&square(0.0, 0.0, 100.0, 100.0)), segments(&hole)];
        let cut = across.clip(&ring);
        assert!((along_edge(&cut, across) - 40.0).abs() < 1e-6, "only the two walls are closed");
        assert!((total(&cut).abs() - 3200.0).abs() < 1e-6);
        // An arch: one contour whose legs are 20 wide and 60 apart.
        let on = |x, y| Point { x, y, on: true };
        let arch = vec![on(0.0, 0.0), on(0.0, 100.0), on(100.0, 100.0), on(100.0, 0.0), on(80.0, 0.0), on(80.0, 80.0), on(20.0, 80.0), on(20.0, 0.0)];
        let legs = across.clip(&[segments(&arch)]);
        assert_eq!(legs.len(), 2, "two separate legs");
        assert!((along_edge(&legs, across) - 40.0).abs() < 1e-6);
        // Overlapping contours, as variable fonts have, keep their shape too.
        let overlap = [segments(&square(0.0, 0.0, 60.0, 100.0)), segments(&square(40.0, 0.0, 100.0, 100.0))];
        assert!((total(&across.clip(&overlap)).abs() - 6000.0).abs() < 1e-6);
        assert!((along_edge(&across.clip(&overlap), across) - 120.0).abs() < 1e-6);
    }

    #[test]
    fn clipping_a_square_keeps_the_right_half_plane() {
        let segs = vec![segments(&square(0.0, 0.0, 100.0, 100.0))];
        let left = Plane { n: P { x: 1.0, y: 0.0 }, d: 30.0 }.clip(&segs);
        assert!((total(&left).abs() - 3000.0).abs() < 1e-6);
        let right = Plane { n: P { x: -1.0, y: 0.0 }, d: -30.0 }.clip(&segs);
        assert!((total(&right).abs() - 7000.0).abs() < 1e-6);
    }

    #[test]
    fn clipping_curves_is_exact() {
        // A circle-like contour of four quadratics.
        let on = |x, y| Point { x, y, on: true };
        let off = |x, y| Point { x, y, on: false };
        let contour = vec![on(100.0, 0.0), off(100.0, 100.0), on(0.0, 100.0), off(-100.0, 100.0), on(-100.0, 0.0), off(-100.0, -100.0), on(0.0, -100.0), off(100.0, -100.0)];
        let segs = segments(&contour);
        let whole = area(&segs).abs();
        let segs = vec![segs];
        for angle in [0.0f64, 37.0, 90.0, 133.0] {
            let n = P { x: angle.to_radians().cos(), y: angle.to_radians().sin() };
            let a = total(&Plane { n, d: 12.5 }.clip(&segs)).abs();
            let b = total(&Plane { n: P { x: -n.x, y: -n.y }, d: -12.5 }.clip(&segs)).abs();
            assert!((a + b - whole).abs() < 1e-6, "angle {angle}: {a} + {b} != {whole}");
        }
    }

    #[test]
    fn every_pattern_covers_the_letter() {
        let set = FontSet::bundled().unwrap();
        let t = set.get(Style::Regular);
        let mut rng = Rng::from_seed([5; 32]);
        for c in ['a', 'g', 'O', '8', 'é', '&', '!', '—'] {
            let glyph = t.glyph(c).unwrap();
            let whole: f64 = glyph.contours.iter().map(|c| area(&segments(c))).sum::<f64>().abs();
            for pattern in cut_patterns(glyph, f64::from(t.units_per_em) * MARGIN_EM, 3, &mut rng) {
                assert!((2..=3).contains(&pattern.len()), "{c:?} has {} shards", pattern.len());
                // Shards overlap, so together they hold at least the whole letter's ink.
                let ink: f64 = pattern
                    .iter()
                    .map(|contours| {
                        contours
                            .iter()
                            .map(|pts| {
                                let pts: Vec<Point> = pts.iter().map(|p| Point { x: p.x as f32, y: p.y as f32, on: p.on }).collect();
                                area(&segments(&pts))
                            })
                            .sum::<f64>()
                            .abs()
                    })
                    .sum();
                assert!(ink >= whole * 0.99, "{c:?}: shards {ink} < letter {whole}");
            }
        }
    }

    #[test]
    fn builds_a_font_with_composites_ttf_parser_reads() {
        let set = FontSet::bundled().unwrap();
        let t = set.get(Style::Regular);
        let mut rng = Rng::from_seed([7; 32]);
        let mut planner = ShardPlanner::new(t, DEFAULT_PATTERNS, DEFAULT_HOMOPHONES);
        let planned: Vec<Vec<Key>> = "Hello".chars().map(|c| planner.plan(c, &mut rng).unwrap()).collect();
        let font = planner.build("UnCaptureTEST".into(), Style::Regular, &HashSet::new(), false, &mut rng).unwrap();
        let face = ttf_parser::Face::parse(&font.bytes, 0).expect("shard font parses");
        assert_eq!(face.number_of_glyphs() as usize, font.glyph_count());
        for (c, keys) in "Hello".chars().zip(&planned) {
            let gids = font.gids(keys);
            assert!(gids.len() >= 2, "{c} drawn by {} shards", gids.len());
            let total: u32 = gids.iter().map(|&g| u32::from(font.advances[g as usize])).sum();
            assert_eq!(total, u32::from(t.advance(c).unwrap()), "exactly one carrier per character");
            for g in gids {
                let alias = font.alias_of_gid[g as usize].unwrap();
                assert_eq!(face.glyph_index(alias).map(|x| x.0), Some(g));
                assert!(face.glyph_bounding_box(ttf_parser::GlyphId(g)).is_some(), "composite has an outline");
            }
        }
        assert!(face.glyph_index('H').is_none());
    }

    #[test]
    fn the_same_letter_encodes_differently_each_time() {
        let set = FontSet::bundled().unwrap();
        let mut rng = Rng::secure();
        let mut planner = ShardPlanner::new(set.get(Style::Regular), DEFAULT_PATTERNS, DEFAULT_HOMOPHONES);
        let plans: Vec<Vec<Key>> = (0..30).map(|_| planner.plan('e', &mut rng).unwrap()).collect();
        let font = planner.build("UnCaptureTEST".into(), Style::Regular, &HashSet::new(), false, &mut rng).unwrap();
        let texts: HashSet<String> = plans.iter().map(|k| font.text(k)).collect();
        assert!(texts.len() > 15, "only {} distinct encodings of 'e'", texts.len());
    }

    #[test]
    fn keyed_fonts_are_deterministic() {
        let set = FontSet::bundled().unwrap();
        let t = set.get(Style::Regular);
        let build = |secret: &str| build_full(t, "abcXYZ".chars(), "UnCaptureK".into(), Style::Regular, &mut Rng::derived("font", secret)).unwrap();
        assert_eq!(build("K").bytes, build("K").bytes);
        assert_ne!(build("K").bytes, build("J").bytes);
        let font = build("K");
        let keys = font.plan('b', &mut Rng::secure()).unwrap();
        assert!(font.gids(&keys).len() >= 2);
    }

    #[test]
    fn homophones_fold_when_the_private_use_area_is_tight() {
        let set = FontSet::bundled().unwrap();
        let mut rng = Rng::secure();
        let mut planner = ShardPlanner::new(set.get(Style::Regular), 2, 3);
        let text: Vec<char> = set.get(Style::Regular).chars().collect();
        for _ in 0..12 {
            for &c in &text {
                planner.plan(c, &mut rng);
            }
        }
        let font = planner.build("UnCaptureTEST".into(), Style::Regular, &HashSet::new(), false, &mut rng).unwrap();
        assert!(font.glyph_count() < 0xFFFF);
    }
}
