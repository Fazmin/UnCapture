//! Writes red-team samples and size/speed figures: the v0.1 one-glyph cipher
//! font against the v0.2 Shards font, for the same text.
//!
//!   cargo run --release -p uncapture-core --example samples -- <text-file> <out-dir>

use std::collections::HashSet;
use std::time::Instant;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use uncapture_core::font::{build_cipher, woff, CipherRequest};
use uncapture_core::web::{self, WebOptions};
use uncapture_core::{FontSet, Rng, Style};

fn time<T>(runs: u32, mut f: impl FnMut() -> T) -> (T, f64) {
    let mut last = f();
    let start = Instant::now();
    for _ in 0..runs {
        last = f();
    }
    (last, start.elapsed().as_secs_f64() * 1000.0 / f64::from(runs))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(input), Some(dir)) = (args.next(), args.next()) else {
        eprintln!("usage: samples <text-file> <out-dir>");
        std::process::exit(2);
    };
    let text = std::fs::read_to_string(input).expect("read text").replace("\r\n", "\n").trim_end().to_string();
    let out = std::path::Path::new(&dir);
    std::fs::create_dir_all(out).expect("out dir");
    let set = FontSet::bundled().expect("bundled fonts");
    let template = set.get(Style::Regular);

    // v0.1: one glyph per letter (no social layers, so the attacks see the font alone).
    let (legacy, legacy_ms) = time(20, || {
        let font = build_cipher(
            CipherRequest { template, chars: text.chars().collect(), family: "UnCaptureLegacy".into(), style: Style::Regular, reserved: HashSet::new() },
            &mut Rng::secure(),
        )
        .unwrap();
        let encoded: String = text.chars().map(|c| font.encode_char(c).unwrap_or(c)).collect();
        (font, encoded)
    });
    std::fs::write(out.join("legacy.ttf"), &legacy.0.bytes).unwrap();
    std::fs::write(out.join("legacy.txt"), &legacy.1).unwrap();

    // v0.2: Shards.
    let opts = WebOptions { style: Style::Regular, key: None, notice: None, frames: 0, reader: None };
    let (shards, shards_ms) = time(20, || web::obscure(&text, template, &opts, &mut Rng::secure()).unwrap());
    std::fs::write(out.join("shards.ttf"), &shards.font).unwrap();
    std::fs::write(out.join("shards.txt"), &shards.encoded).unwrap();
    std::fs::write(out.join("shards.woff"), woff::from_ttf(&shards.font)).unwrap();
    std::fs::write(out.join("plain.txt"), &text).unwrap();

    let short = "The lighthouse keeper wrote every evening, long after the last ferry had gone. She kept it.";
    let short_legacy = build_cipher(
        CipherRequest { template, chars: short.chars().collect(), family: "UnCaptureLegacy".into(), style: Style::Regular, reserved: HashSet::new() },
        &mut Rng::secure(),
    )
    .unwrap();
    let short_shards = web::obscure(short, template, &opts, &mut Rng::secure()).unwrap();
    let keyed = web::keyed_font(template, "0123-4567-89AB-CDEF-GHJK-MNPQ", Style::Regular).unwrap();
    let b64 = |bytes: &[u8]| BASE64.encode(bytes).len();
    println!(
        "{}",
        serde_json::json!({
            "characters": text.chars().count(),
            "legacy": { "buildMs": legacy_ms, "fontTtf": legacy.0.bytes.len(), "embeddedFont": b64(&legacy.0.bytes), "encodedUtf8": legacy.1.len(), "shortEmbeddedFont": b64(&short_legacy.bytes) },
            "shards": {
                "buildMs": shards_ms, "fontTtf": shards.font.len(), "fontWoff": woff::from_ttf(&shards.font).len(),
                "embeddedFont": b64(&woff::from_ttf(&shards.font)), "encodedUtf8": shards.encoded.len(),
                "shortEmbeddedFont": b64(&woff::from_ttf(&short_shards.font)), "keyedTtf": keyed.bytes.len(), "keyedWoff": woff::from_ttf(&keyed.bytes).len()
            },
            "coverage": shards.coverage,
        })
    );
}
