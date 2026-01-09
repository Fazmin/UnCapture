//! Times Document mode on a generated multi-page PDF (default options).
//! Compiles against both v0.1 and v0.2 of the engine, for comparison.
//!
//!   cargo run --release -p uncapture-core --example bench_pdf -- <pages> <out.pdf>

use std::time::Instant;

use lopdf::{dictionary, Document, Object, Stream};
use uncapture_core::document::{protect, DocumentOptions};
use uncapture_core::{FontSet, Rng};

const LINES: [&str; 6] = [
    "INT. LIGHTHOUSE - NIGHT. The keeper writes by lamplight, slow and careful.",
    "She keeps the notebooks in a tin box under the stairs, away from the gulls.",
    "\"Nobody reads these,\" her brother says. \"Then nobody can take them.\"",
    "By 1987 there were 42 notebooks: storms, ships, birds and the price of oil.",
    "Some pages are only lists. Others run on for hours: a letter never sent.",
    "When the light is automated, the council offers to archive them. She says no.",
];

fn source(pages: usize) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Courier" });
    let mut kids = Vec::new();
    for p in 0..pages {
        let mut content = String::from("BT /F1 12 Tf 14 TL 72 720 Td\n");
        for i in 0..50 {
            content.push_str(&format!("({}) Tj T*\n", LINES[(p + i) % LINES.len()]));
        }
        content.push_str("ET");
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
        kids.push(Object::Reference(doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Contents" => content_id, "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        })));
    }
    let count = kids.len() as i64;
    doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count }));
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn main() {
    let mut args = std::env::args().skip(1);
    let pages: usize = args.next().and_then(|p| p.parse().ok()).unwrap_or(110);
    let out = args.next().unwrap_or_else(|| "bench.pdf".into());
    let fonts = FontSet::bundled().unwrap();
    let input = source(pages);
    let start = Instant::now();
    let protected = protect(&input, "bench.pdf", &fonts, &DocumentOptions::default(), &mut Rng::secure()).unwrap();
    let seconds = start.elapsed().as_secs_f64();
    std::fs::write(&out, &protected.pdf).unwrap();
    println!("pages={pages} characters={} seconds={seconds:.2} kb={}", protected.summary.characters, protected.pdf.len() / 1024);
}
