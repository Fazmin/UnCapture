//! Glyph outlines as TrueType-style contours: on-curve points with at most one
//! off-curve (quadratic) control point between them. CFF cubics are
//! approximated with quadratics so OpenType/CFF fonts work as templates too.

use ttf_parser::{Face, GlyphId, OutlineBuilder};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
    pub on: bool,
}

/// A closed contour that starts on an on-curve point and never has two
/// off-curve points in a row.
pub type Contour = Vec<Point>;

pub(crate) fn extract(face: &Face, id: GlyphId) -> Vec<Contour> {
    let mut collector = Collector::default();
    face.outline_glyph(id, &mut collector);
    collector.finish();
    collector.contours
}

#[derive(Default)]
struct Collector {
    contours: Vec<Contour>,
    current: Contour,
    last: (f32, f32),
}

const fn on(x: f32, y: f32) -> Point {
    Point { x, y, on: true }
}

const fn off(x: f32, y: f32) -> Point {
    Point { x, y, on: false }
}

impl Collector {
    fn finish(&mut self) {
        let mut contour = std::mem::take(&mut self.current);
        // Drop an explicit closing point that repeats the start.
        while contour.len() > 1 {
            let (first, last) = (contour[0], contour[contour.len() - 1]);
            if last.on && (last.x - first.x).abs() < 0.01 && (last.y - first.y).abs() < 0.01 {
                contour.pop();
            } else {
                break;
            }
        }
        if contour.len() >= 2 {
            self.contours.push(contour);
        }
    }
}

impl OutlineBuilder for Collector {
    fn move_to(&mut self, x: f32, y: f32) {
        self.finish();
        self.current.push(on(x, y));
        self.last = (x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.current.push(on(x, y));
        self.last = (x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.current.push(off(x1, y1));
        self.current.push(on(x, y));
        self.last = (x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let p0 = self.last;
        for (c, end) in cubic_to_quads(p0, (x1, y1), (x2, y2), (x, y)) {
            self.current.push(off(c.0, c.1));
            self.current.push(on(end.0, end.1));
        }
        self.last = (x, y);
    }

    fn close(&mut self) {
        self.finish();
    }
}

type P = (f32, f32);

fn lerp(a: P, b: P, t: f32) -> P {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

/// Split a cubic into four pieces and fit one quadratic to each.
fn cubic_to_quads(p0: P, p1: P, p2: P, p3: P) -> Vec<(P, P)> {
    fn split(p0: P, p1: P, p2: P, p3: P) -> [(P, P, P, P); 2] {
        let a = lerp(p0, p1, 0.5);
        let b = lerp(p1, p2, 0.5);
        let c = lerp(p2, p3, 0.5);
        let d = lerp(a, b, 0.5);
        let e = lerp(b, c, 0.5);
        let m = lerp(d, e, 0.5);
        [(p0, a, d, m), (m, e, c, p3)]
    }
    let mut out = Vec::with_capacity(4);
    for half in split(p0, p1, p2, p3) {
        for (q0, q1, q2, q3) in split(half.0, half.1, half.2, half.3) {
            let control = (
                (3.0 * (q1.0 + q2.0) - q0.0 - q3.0) / 4.0,
                (3.0 * (q1.1 + q2.1) - q0.1 - q3.1) / 4.0,
            );
            out.push((control, q3));
        }
    }
    out
}
