//! Writes embeds with a plain text button for tests/reader-check.mjs: static, time
//! split, and two on one page that share a font key.
//!
//!   cargo run --release -p uncapture-core --example reader_samples -- <text-file> <out-dir>

use uncapture_core::web::{self, WebOptions};
use uncapture_core::{FontSet, Rng, Style};

fn main() {
    let mut args = std::env::args().skip(1);
    let text = std::fs::read_to_string(args.next().expect("text file")).unwrap().replace("\r\n", "\n").trim_end().to_string();
    let out = std::path::PathBuf::from(args.next().expect("out dir"));
    std::fs::create_dir_all(&out).unwrap();
    let set = FontSet::bundled().unwrap();
    let make = |text: &str, key, frames| {
        let options = WebOptions { style: Style::Regular, key, notice: Some(web::DEFAULT_NOTICE), frames, reader: Some("Read as plain text") };
        web::obscure(text, set.get(Style::Regular), &options, &mut Rng::secure()).unwrap()
    };
    let key = Some("0123-4567-89AB-CDEF-GHJK-MNPQ");
    let second = "A second text on the same page.\n\nПривіт, with a new paragraph.";
    let pair = format!("{}{}", make(&text, key, 0).html, make(second, key, 0).html);
    let samples = serde_json::json!({
        "text": text,
        "second": second,
        "static": make(&text, None, 0).document,
        "split": make(&text, None, 3).document,
        "pair": format!("<!doctype html><meta charset=\"utf-8\"><style>button{{display:inline-block}}</style>{pair}"),
    });
    std::fs::write(out.join("reader-samples.json"), samples.to_string()).unwrap();
}
