//! Writes the Mark files and the Gate worker for a site, the same files the
//! app's "Your site" page makes.
//!
//!   cargo run -p uncapture-core --example site_files -- https://example.com out-dir

use uncapture_core::mark::{new_secret, Site, SiteSettings};
use uncapture_core::Rng;

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(url), Some(dir)) = (args.next(), args.next()) else {
        eprintln!("usage: site_files <site-url> <output-dir>");
        std::process::exit(2);
    };
    let site = Site::new(&SiteSettings { site: url, ..Default::default() }).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let secret = new_secret(&mut Rng::secure());
    for file in site.files(&secret).expect("files") {
        let path = std::path::Path::new(&dir).join(&file.name);
        std::fs::create_dir_all(path.parent().unwrap()).expect("create dir");
        std::fs::write(&path, file.body).expect("write");
        println!("{}  ({})", path.display(), file.layer);
    }
}
