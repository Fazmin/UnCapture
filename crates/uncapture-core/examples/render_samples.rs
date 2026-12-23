//! Writes, for each bundled style, the plain text and its Shards encoding plus
//! the WOFF, for the browser fidelity check (tests/render-check.mjs).
//!
//!   cargo run -p uncapture-core --example render_samples -- <text-file> <out-dir>

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use uncapture_core::font::woff;
use uncapture_core::web::{self, WebOptions};
use uncapture_core::{FontSet, Rng, Style};

fn main() {
    let mut args = std::env::args().skip(1);
    let text = std::fs::read_to_string(args.next().expect("text file")).unwrap().replace("\r\n", "\n");
    let text: String = text.lines().take(4).collect::<Vec<_>>().join("\n");
    let out = std::path::PathBuf::from(args.next().expect("out dir"));
    std::fs::create_dir_all(&out).unwrap();
    let set = FontSet::bundled().unwrap();
    let mut entries = Vec::new();
    for style in Style::ALL {
        let r = web::obscure(&text, set.get(style), &WebOptions { style, key: None, notice: None, frames: 0, reader: None }, &mut Rng::secure()).unwrap();
        entries.push(serde_json::json!({ "style": style, "plain": text, "encoded": r.encoded, "woff": BASE64.encode(woff::from_ttf(&r.font)) }));
    }
    std::fs::write(out.join("render-samples.json"), serde_json::to_string(&entries).unwrap()).unwrap();
}
