//! Writes time split samples for the screenshot tests (`tests/timesplit-check.mjs`):
//! the same text as plain Shards and as 2- and 3-frame time split, each with its
//! font, encoded text, per-frame text and paste-ready embed.
//!
//!   cargo run --release -p uncapture-core --example timesplit_samples -- <text-file> <out-dir>

use std::path::Path;

use uncapture_core::web::{self, WebOptions};
use uncapture_core::{FontSet, Rng, Style};

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(input), Some(dir)) = (args.next(), args.next()) else {
        eprintln!("usage: timesplit_samples <text-file> <out-dir>");
        std::process::exit(2);
    };
    let text = std::fs::read_to_string(input).expect("read text").replace("\r\n", "\n").trim_end().to_string();
    let out = Path::new(&dir);
    std::fs::create_dir_all(out).expect("out dir");
    let set = FontSet::bundled().expect("bundled fonts");
    let template = set.get(Style::Regular);
    std::fs::write(out.join("plain.txt"), &text).unwrap();

    let mut samples = Vec::new();
    for frames in [0u8, 2, 3] {
        let options = WebOptions { style: Style::Regular, key: None, notice: None, frames, reader: None };
        let r = web::obscure(&text, template, &options, &mut Rng::secure()).expect("obscure");
        let name = if frames == 0 { "shards".to_string() } else { format!("split{frames}") };
        std::fs::write(out.join(format!("{name}.ttf")), &r.font).unwrap();
        std::fs::write(out.join(format!("{name}.txt")), &r.encoded).unwrap();
        std::fs::write(out.join(format!("{name}.html")), &r.html).unwrap();
        for (k, frame) in r.frames.iter().enumerate() {
            std::fs::write(out.join(format!("{name}-frame{k}.txt")), frame).unwrap();
        }
        samples.push(serde_json::json!({
            "name": name,
            "frames": frames,
            "family": r.family,
            "glyphs": r.glyphs,
            "fontTtf": r.font.len(),
            "embedHtml": r.html.len(),
            "encodedUtf8": r.encoded.len(),
        }));
    }
    let index = serde_json::json!({ "characters": text.chars().count(), "samples": samples });
    std::fs::write(out.join("timesplit-samples.json"), serde_json::to_string_pretty(&index).unwrap()).unwrap();
    println!("{index}");
}
