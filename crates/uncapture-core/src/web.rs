//! Web mode: text drawn by a one-off Shards font (see [`crate::font::shards`]),
//! delivered as an HTML snippet with the font embedded as WOFF and an
//! optional visible rights line.
//!
//! **Time split** (experimental, [`WebOptions::frames`]): the snippet stacks two
//! or three copies of the text and a few lines of script show one copy per
//! screen refresh. The shards of every letter are dealt out across the copies,
//! so the eye merges them into whole letters while any single frame (one
//! screenshot) holds only fragments. Without script, or when the reader asks
//! for reduced motion, every copy shows at once and the text reads normally.

use std::collections::{HashMap, HashSet};

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use serde::Serialize;
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

use crate::font::shards::{self, Key, DEFAULT_HOMOPHONES, DEFAULT_PATTERNS};
use crate::font::{keyed_charset, woff, ShardFont, ShardPlanner, Style, Template};
use crate::social::is_invisible;
use crate::reader::{self, Sealed};
use crate::{check_text, keys, mark, Error, Result, Rng};

/// The default rights line: a plain, visible statement that machines are meant to read.
pub const DEFAULT_NOTICE: &str = mark::RIGHTS_TEXT;

pub struct WebOptions<'a> {
    pub style: Style,
    /// Use the font for this key (shared between texts) instead of a one-off font.
    pub key: Option<&'a str>,
    /// Visible rights line to put under the text, if any.
    pub notice: Option<&'a str>,
    /// Time split: show each letter's shards over this many alternating screen
    /// frames. 0 or 1 is off; at most [`MAX_FRAMES`]. Needs a one-off font.
    pub frames: u8,
    /// The wording of a plain text button to put above the text, if any (see [`crate::reader`]).
    pub reader: Option<&'a str>,
}

/// Most frames time split deals shards over.
pub const MAX_FRAMES: u8 = 4;

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Coverage {
    pub substituted: usize,
    pub unsupported: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct WebResult {
    pub family: String,
    pub style: Style,
    /// The obscured text: two or three private-use characters per letter.
    pub encoded: String,
    /// Time split frames (empty when off): `encoded` with the shards each frame
    /// leaves out replaced by blank glyphs of the same advance.
    pub frames: Vec<String>,
    /// The TrueType font (for self-hosting and history).
    #[serde(skip)]
    pub font: Vec<u8>,
    pub font_base64: String,
    /// `<family>.ttf`, for self-hosting.
    pub filename: String,
    /// CSS that loads the font from `filename`.
    pub css: String,
    /// CSS with the font inlined as a WOFF data URL.
    pub embedded_css: String,
    /// Paste-ready HTML snippet with the font inlined.
    pub html: String,
    /// A complete standalone HTML page.
    pub document: String,
    pub coverage: Coverage,
    /// Glyphs in the font (shards and their composite aliases).
    pub glyphs: usize,
    pub key: Option<String>,
    /// The text had been through Social post mode and was restored before encoding.
    pub unscrambled: bool,
}

enum Token {
    Raw(String),
    Shards(Vec<Key>, String),
}

/// The character a grapheme is drawn with, and invisible joiners left attached to it.
fn split(grapheme: &str) -> Option<(char, &str)> {
    let mut chars = grapheme.chars();
    let base = chars.next()?;
    let rest = chars.as_str();
    rest.chars().all(|c| matches!(c, '\u{034F}' | '\u{200C}' | '\u{200D}')).then_some((base, rest))
}

fn skip_in_coverage(grapheme: &str) -> bool {
    grapheme.chars().all(|ch| ch.is_whitespace() || is_invisible(ch) || ch.is_control())
}

/// The words `text` stands for: restored if they had been through Social post
/// mode (then the flag is true), with accents composed.
pub fn plain_text(text: &str) -> (String, bool) {
    let restored = crate::social::unscramble(text);
    (restored.as_deref().unwrap_or(text).nfc().collect(), restored.is_some())
}

/// Obscure `text` for a web page.
pub fn obscure(text: &str, template: &Template, options: &WebOptions<'_>, rng: &mut Rng) -> Result<WebResult> {
    check_text(text)?;
    if options.frames > MAX_FRAMES {
        return Err(Error::Input(format!("Time split works with up to {MAX_FRAMES} frames.")));
    }
    let time_split = options.frames >= 2;
    if time_split && options.key.is_some() {
        return Err(Error::Input(
            "Time split needs a one-off font. Turn off the font key, or turn off time split.".into(),
        ));
    }
    let (text, unscrambled) = plain_text(text);
    let reserved: HashSet<u32> = text.chars().map(|c| c as u32).filter(|cp| (0xE000..=0xF8FF).contains(cp)).collect();
    let mut coverage = Coverage::default();

    let (font, encoded) = match options.key {
        Some(raw) => {
            let code = keys::parse(raw).ok_or_else(|| Error::Input("That font key isn't valid.".into()))?;
            let font = keyed_font(template, &code, options.style)?;
            if font.alias_of_gid.iter().flatten().any(|alias| reserved.contains(&(*alias as u32))) {
                return Err(Error::Input(
                    "The text contains private-use characters that clash with this font key. Turn the key off to obscure it.".into(),
                ));
            }
            let mut encoded = String::with_capacity(text.len() * 8);
            for g in text.graphemes(true) {
                match split(g).and_then(|(base, rest)| font.plan(base, rng).map(|keys| (keys, rest))) {
                    Some((keys, rest)) => {
                        coverage.substituted += 1;
                        encoded.push_str(&font.text(&keys));
                        encoded.push_str(rest);
                    }
                    None => {
                        if !skip_in_coverage(g) {
                            coverage.unsupported += 1;
                        }
                        encoded.push_str(g);
                    }
                }
            }
            (font, encoded)
        }
        None => {
            let mut planner = ShardPlanner::new(template, DEFAULT_PATTERNS, DEFAULT_HOMOPHONES);
            if time_split {
                planner = planner.with_blanks();
            }
            let mut tokens = Vec::new();
            for g in text.graphemes(true) {
                match split(g).and_then(|(base, rest)| planner.plan(base, rng).map(|keys| (keys, rest))) {
                    Some((keys, rest)) => {
                        coverage.substituted += 1;
                        tokens.push(Token::Shards(keys, rest.to_string()));
                    }
                    None => {
                        if !skip_in_coverage(g) {
                            coverage.unsupported += 1;
                        }
                        tokens.push(Token::Raw(g.to_string()));
                    }
                }
            }
            if planner.is_empty() {
                return Err(Error::Input("None of these characters can be drawn by the cipher font.".into()));
            }
            let font = planner.build(keys::random_family(rng), options.style, &reserved, false, rng)?;
            let encoded = tokens
                .iter()
                .map(|t| match t {
                    Token::Raw(s) => s.clone(),
                    Token::Shards(keys, rest) => font.text(keys) + rest,
                })
                .collect();
            (font, encoded)
        }
    };
    let frames = split_frames(&encoded, &font.bytes, options.frames)?;
    let sealed = options.reader.map(|label| reader::seal(&text, label, rng));
    let mut result = assemble(font, encoded, frames, coverage, options.key.and_then(keys::parse), options.notice, sealed.as_ref());
    result.unscrambled = unscrambled;
    Ok(result)
}

fn private_use(c: char) -> bool {
    ('\u{E000}'..='\u{F8FF}').contains(&c)
}

/// Time split: `encoded` as `count` frames for a page to show in turn, one per
/// screen refresh (none when `count` is below 2).
///
/// Shards are dealt to the frames in turn along the text, so the shards of one
/// letter (always next to each other) land in different frames and no frame
/// holds a whole letter cut in two or more pieces. In each frame, the shards it
/// leaves out are replaced by blank glyphs of the same advance, so every frame
/// lays out, and breaks lines, exactly like the full text. Everything else
/// (spaces, unsupported characters) is in every frame. Needs a font built with
/// blanks ([`ShardPlanner::with_blanks`]); works from the font file alone, so
/// history can rebuild the frames.
pub fn split_frames(encoded: &str, ttf: &[u8], count: u8) -> Result<Vec<String>> {
    let count = usize::from(count);
    if count < 2 {
        return Ok(Vec::new());
    }
    let face = ttf_parser::Face::parse(ttf, 0).map_err(|e| Error::Font(format!("unreadable font ({e})")))?;
    // Private-use code points drawn by an empty glyph, by advance.
    let mut blank: HashMap<u16, char> = HashMap::new();
    if let Some(cmap) = face.tables().cmap {
        for sub in cmap.subtables {
            if !sub.is_unicode() {
                continue;
            }
            sub.codepoints(|cp| {
                let Some(c) = char::from_u32(cp).filter(|&c| private_use(c)) else { return };
                if let Some(g) = face.glyph_index(c) {
                    if face.glyph_bounding_box(g).is_none() {
                        blank.entry(face.glyph_hor_advance(g).unwrap_or(0)).or_insert(c);
                    }
                }
            });
        }
    }
    let missing = || Error::Font("This font was made without time split.".into());
    if !blank.contains_key(&0) {
        return Err(missing());
    }
    // Per character: Some(blank) for a shard, None for anything drawn in every frame.
    let mut kind: HashMap<char, Option<char>> = HashMap::new();
    let mut frames = vec![String::with_capacity(encoded.len()); count];
    let mut turn = 0usize;
    for c in encoded.chars() {
        let gap = match kind.get(&c) {
            Some(&k) => k,
            None => {
                let k = match face.glyph_index(c).filter(|&g| private_use(c) && face.glyph_bounding_box(g).is_some()) {
                    Some(g) => Some(*blank.get(&face.glyph_hor_advance(g).unwrap_or(0)).ok_or_else(missing)?),
                    None => None,
                };
                kind.insert(c, k);
                k
            }
        };
        match gap {
            Some(gap) => {
                for (i, frame) in frames.iter_mut().enumerate() {
                    frame.push(if i == turn % count { c } else { gap });
                }
                turn += 1;
            }
            None => frames.iter_mut().for_each(|f| f.push(c)),
        }
    }
    Ok(frames)
}

/// Rebuild the deterministic, reusable font for a key.
pub fn keyed_font(template: &Template, code: &str, style: Style) -> Result<ShardFont> {
    let mut rng = Rng::derived(&format!("shards/{}", style.subfamily()), code);
    shards::build_full(template, keyed_charset(), keys::family_for(code, style), style, &mut rng)
}

pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

fn text_rules(family: &str) -> String {
    format!(
        "font-family:{family},sans-serif;white-space:pre-wrap;direction:ltr;unicode-bidi:isolate;\
         font-weight:normal;font-style:normal;font-synthesis:none;"
    )
}

/// `@font-face` plus the class rule for `family`, loading the font from `source`.
pub fn font_face_css(family: &str, source: &str, format: &str) -> String {
    format!(
        "@font-face{{font-family:{family};src:url({source}) format('{format}');font-weight:normal;\
         font-style:normal;font-display:block;}}.{family}{{{}}}",
        text_rules(family)
    )
}

/// Every output format for a font and its encoded text. Also used to rebuild
/// snippets from history (which keeps the TrueType font).
pub struct Outputs {
    pub font_base64: String,
    pub filename: String,
    pub css: String,
    pub embedded_css: String,
    pub html: String,
    pub document: String,
}

/// Shows one time split frame per screen refresh. It finds its block by class
/// (the family is unique to the text), so it still works when a site builder
/// moves the script. Without it, or under reduced motion, every frame shows.
fn split_script(family: &str) -> String {
    format!(
        "<script>(function(){{if(!window.requestAnimationFrame||(window.matchMedia&&matchMedia(\"(prefers-reduced-motion: reduce)\").matches))return;\
         document.querySelectorAll(\".{family}\").forEach(function(e){{if(e.__uc||e.children.length<2)return;e.__uc=1;\
         var n=e.children.length,f=0;(function t(){{f=(f+1)%n;e.setAttribute(\"data-frame\",f);requestAnimationFrame(t)}})()}})}})()</script>"
    )
}

/// Stacks the frames in one grid cell; once the script sets `data-frame`, only that frame is opaque.
fn split_css(family: &str, count: usize) -> String {
    let shown: Vec<String> = (0..count).map(|k| format!(".{family}[data-frame=\"{k}\"]>:nth-child({})", k + 1)).collect();
    format!(
        ".{family}>div{{grid-area:1/1;will-change:opacity}}.{family}[data-frame]>div{{opacity:0}}{}{{opacity:1}}",
        shown.join(",")
    )
}

pub fn outputs(family: &str, encoded: &str, frames: &[String], ttf: &[u8], notice: Option<&str>, reader: Option<&Sealed>) -> Outputs {
    let woff_base64 = BASE64.encode(woff::from_ttf(ttf));
    let filename = format!("{family}.ttf");
    let embedded_css = font_face_css(family, &format!("data:font/woff;base64,{woff_base64}"), "woff");
    let rights = notice.map(str::trim).filter(|n| !n.is_empty()).map(mark::rights_line_html).unwrap_or_default();
    let (button, id, opener) = match reader {
        Some(s) => (s.button.as_str(), format!(" id=\"{}\"", s.id), reader::SCRIPT),
        None => ("", String::new(), ""),
    };
    let html = if frames.len() >= 2 {
        let layers: String = frames.iter().map(|f| format!("<div>{}</div>", escape_html(f))).collect();
        format!(
            "<style>{embedded_css}{}</style>{button}<div{id} class=\"{family}\" style=\"{}display:grid;\">{layers}</div>{}{rights}{opener}",
            split_css(family, frames.len()),
            text_rules(family),
            split_script(family)
        )
    } else {
        format!(
            "<style>{embedded_css}</style>{button}<div{id} class=\"{family}\" style=\"{}\">{}</div>{rights}{opener}",
            text_rules(family),
            escape_html(encoded)
        )
    };
    let document = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <meta name=\"tdm-reservation\" content=\"1\"><meta name=\"robots\" content=\"noai, noimageai\">\
         <title>Protected text</title></head><body>{html}</body></html>"
    );
    Outputs { font_base64: BASE64.encode(ttf), css: font_face_css(family, &filename, "truetype"), filename, embedded_css, html, document }
}

fn assemble(
    font: ShardFont,
    encoded: String,
    frames: Vec<String>,
    coverage: Coverage,
    key: Option<String>,
    notice: Option<&str>,
    reader: Option<&Sealed>,
) -> WebResult {
    let out = outputs(&font.family, &encoded, &frames, &font.bytes, notice, reader);
    WebResult {
        glyphs: font.glyph_count(),
        family: font.family,
        style: font.style,
        encoded,
        frames,
        font: font.bytes,
        font_base64: out.font_base64,
        filename: out.filename,
        css: out.css,
        embedded_css: out.embedded_css,
        html: out.html,
        document: out.document,
        coverage,
        key,
        unscrambled: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::FontSet;

    fn pua(c: char) -> bool {
        ('\u{E000}'..='\u{F8FF}').contains(&c)
    }

    #[test]
    fn encodes_supported_characters_into_private_use() {
        let set = FontSet::bundled().unwrap();
        let mut rng = Rng::from_seed([11; 32]);
        let opts = WebOptions { style: Style::Regular, key: None, notice: Some(DEFAULT_NOTICE), frames: 0, reader: None };
        let r = obscure("Hello, café — 你好", set.get(Style::Regular), &opts, &mut rng).unwrap();

        let visible: String = r.encoded.chars().filter(|&c| !is_invisible(c)).collect();
        assert!(!visible.contains("Hello") && !visible.chars().any(|c| c.is_ascii_alphabetic()));
        assert!(visible.contains("你好"), "unsupported characters pass through");
        assert_eq!(r.coverage.unsupported, 2);
        assert_eq!(r.coverage.substituted, "Hello,café—".chars().count());
        assert!(r.html.contains(&r.family) && r.html.contains("data:font/woff;base64,") && r.html.contains("format('woff')"));
        assert!(r.html.contains("class=\"uncapture-rights\"") && r.html.contains("Text and data mining reserved"));
        assert!(!r.html.contains("aria-hidden"), "no hidden text any more");
        assert!(r.document.contains("tdm-reservation"));
        let private_use = r.encoded.chars().filter(|&c| pua(c)).count();
        assert!(private_use >= 2 * r.coverage.substituted - 2, "about 2-3 shards per character, got {private_use}");
    }

    #[test]
    fn social_output_is_restored_before_encoding() {
        // People paste Social post output (which Social copies to the clipboard)
        // into Web page. Its bidi controls reorder the shards and break the drawing,
        // and its lookalikes aren't in the font, so the letters must be restored first.
        let set = FontSet::bundled().unwrap();
        let mut rng = Rng::from_seed([21; 32]);
        let original = "THE CASE AGAINST\nCommon Sense Media (2026): 81% of 9- to 12-year-olds use AI.";
        let pasted = crate::social::obscure(original, &Default::default(), &mut rng).unwrap().text;
        let opts = WebOptions { style: Style::Regular, key: None, notice: None, frames: 0, reader: None };
        let r = obscure(&pasted, set.get(Style::Regular), &opts, &mut rng).unwrap();
        let bidi = ['\u{202E}', '\u{202C}', '\u{2066}', '\u{2069}'];
        assert!(!r.encoded.contains(bidi), "bidi controls removed");
        assert_eq!(r.coverage.unsupported, 0, "every letter is in the font");
        assert!(r.unscrambled);
        let clean = obscure(original, set.get(Style::Regular), &opts, &mut rng).unwrap();
        assert!(!clean.unscrambled);
    }

    #[test]
    fn layout_is_preserved_glyph_for_glyph() {
        // The shards of every character advance exactly as far as the original character.
        let set = FontSet::bundled().unwrap();
        let t = set.get(Style::Regular);
        let text = "Wolves, quietly — “AVA” 42!";
        let r = obscure(text, t, &WebOptions { style: Style::Regular, key: None, notice: None, frames: 0, reader: None }, &mut Rng::secure()).unwrap();
        let face = ttf_parser::Face::parse(&r.font, 0).unwrap();
        let drawn: u32 = r.encoded.chars().map(|c| u32::from(face.glyph_hor_advance(face.glyph_index(c).unwrap()).unwrap())).sum();
        let original: u32 = text.chars().map(|c| u32::from(t.advance(c).unwrap())).sum();
        assert_eq!(drawn, original);
        assert!(!r.html.contains("uncapture-rights"));
    }

    #[test]
    fn one_off_fonts_only_carry_used_characters() {
        let set = FontSet::bundled().unwrap();
        let opts = WebOptions { style: Style::Regular, key: None, notice: None, frames: 0, reader: None };
        let small = obscure("abcabc", set.get(Style::Regular), &opts, &mut Rng::secure()).unwrap();
        let large = obscure("abcdefghijklmnopqrstuvwxyz", set.get(Style::Regular), &opts, &mut Rng::secure()).unwrap();
        assert!(small.glyphs < large.glyphs / 3, "{} vs {}", small.glyphs, large.glyphs);
        assert!(small.font.len() < 12_000, "short-text font is {} bytes", small.font.len());
    }

    #[test]
    fn keyed_fonts_are_shared_between_texts() {
        let set = FontSet::bundled().unwrap();
        let key = "0123-4567-89AB-CDEF-GHJK-MNPQ";
        let opts = WebOptions { style: Style::Regular, key: Some(key), notice: None, frames: 0, reader: None };
        let a = obscure("first text", set.get(Style::Regular), &opts, &mut Rng::secure()).unwrap();
        let b = obscure("second text", set.get(Style::Regular), &opts, &mut Rng::secure()).unwrap();
        assert_eq!(a.family, b.family);
        assert_eq!(a.font, b.font);
        assert_eq!(a.key.as_deref(), Some(key));
        assert!(!a.encoded.chars().any(|c| c.is_ascii_alphabetic()));

        let bold = WebOptions { style: Style::Bold, key: Some(key), notice: None, frames: 0, reader: None };
        let c = obscure("first text", set.get(Style::Bold), &bold, &mut Rng::secure()).unwrap();
        assert_ne!(a.family, c.family);
    }

    #[test]
    fn keyed_font_size_is_reasonable() {
        let set = FontSet::bundled().unwrap();
        let font = keyed_font(set.get(Style::Regular), "0123-4567-89AB-CDEF-GHJK-MNPQ", Style::Regular).unwrap();
        let packed = woff::from_ttf(&font.bytes);
        assert!(packed.len() < 60_000, "keyed font is {} bytes as WOFF ({} as TTF)", packed.len(), font.bytes.len());
    }

    #[test]
    fn keyed_fonts_stay_interchangeable() {
        // People host these files. In every version a key must give each fragment the
        // same code point, width and extent, so new text works with an old file.
        // (These values match the fonts v0.1.16 made.)
        let set = FontSet::bundled().unwrap();
        let hash = |style| {
            use sha2::{Digest, Sha256};
            let font = keyed_font(set.get(style), "0123-4567-89AB-CDEF-GHJK-MNPQ", style).unwrap();
            let face = ttf_parser::Face::parse(&font.bytes, 0).unwrap();
            let mut hash = Sha256::new();
            for c in ('\u{E000}'..='\u{F8FF}').filter(|&c| face.glyph_index(c).is_some()) {
                let g = face.glyph_index(c).unwrap();
                let b = face.glyph_bounding_box(g).unwrap();
                hash.update((c as u32).to_be_bytes());
                hash.update(g.0.to_be_bytes());
                hash.update(face.glyph_hor_advance(g).unwrap().to_be_bytes());
                hash.update(b.x_min.to_be_bytes());
                hash.update(b.x_max.to_be_bytes());
            }
            hash.finalize()[..8].iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        assert_eq!(Style::ALL.map(hash), ["033220884365c22a", "712988e41c8c24f9", "8cbc75c6af2da616", "448c42fbc0af5d4f"]);
    }

    #[test]
    fn greek_and_cyrillic_are_obscured() {
        let set = FontSet::bundled().unwrap();
        for text in ["Привіт, світе! Ґанок їжака.", "Съешь же ещё этих мягких французских булок. № 5", "Ξεσκεπάζω την ψυχοφθόρα βδελυγμία."] {
            for style in Style::ALL {
                let opts = WebOptions { style, key: None, notice: None, frames: 0, reader: None };
                let r = obscure(text, set.get(style), &opts, &mut Rng::secure()).unwrap();
                assert_eq!(r.coverage.unsupported, 0, "{style:?} {text}");
                assert!(!r.encoded.contains(char::is_alphabetic) || r.encoded.chars().filter(|c| c.is_alphabetic()).all(pua), "{text}");
            }
        }
    }

    #[test]
    fn the_plain_text_button_is_optional_and_never_leaks_the_words() {
        let set = FontSet::bundled().unwrap();
        for frames in [0, 3] {
            let opts = WebOptions { style: Style::Regular, key: None, notice: None, frames, reader: Some("Open") };
            let r = obscure("Lighthouse keeper", set.get(Style::Regular), &opts, &mut Rng::secure()).unwrap();
            assert_eq!(r.html.matches("<button").count(), 1);
            assert!(r.html.find("<button") < r.html.find("<div"), "the button comes before the text it opens");
            assert!(!r.html.contains("Lighthouse") && !r.html.contains(&BASE64.encode("Lighthouse keeper")));
            assert!(!r.css.contains("button"));
        }
        assert!(!obscure_split("Lighthouse", 0).html.contains("<button"));
    }

    #[test]
    fn html_is_escaped() {
        assert_eq!(escape_html("<a href=\"x\">'&'</a>"), "&lt;a href=&quot;x&quot;&gt;&#39;&amp;&#39;&lt;/a&gt;");
    }

    fn obscure_split(text: &str, frames: u8) -> WebResult {
        let set = FontSet::bundled().unwrap();
        let opts = WebOptions { style: Style::Regular, key: None, notice: None, frames, reader: None };
        obscure(text, set.get(Style::Regular), &opts, &mut Rng::secure()).unwrap()
    }

    #[test]
    fn time_split_frames_line_up_and_never_hold_a_whole_letter() {
        for count in [2u8, 3] {
            let r = obscure_split("Wolves, quietly — “AVA” 42!\nSecond line, 你好 too.", count);
            assert_eq!(r.frames.len(), usize::from(count));
            let face = ttf_parser::Face::parse(&r.font, 0).unwrap();
            let advance = |c: char| face.glyph_index(c).and_then(|g| face.glyph_hor_advance(g));
            let inked = |c: char| face.glyph_index(c).and_then(|g| face.glyph_bounding_box(g)).is_some();
            let full: Vec<char> = r.encoded.chars().collect();
            let frames: Vec<Vec<char>> = r.frames.iter().map(|f| f.chars().collect()).collect();
            assert!(frames.iter().all(|f| f.len() == full.len()), "frames align character for character");

            let mut holders = Vec::new();
            for (i, &c) in full.iter().enumerate() {
                let here: Vec<char> = frames.iter().map(|f| f[i]).collect();
                if pua(c) && inked(c) {
                    let with: Vec<usize> = (0..here.len()).filter(|&k| here[k] == c).collect();
                    assert_eq!(with.len(), 1, "each shard is drawn in exactly one frame");
                    for (k, &g) in here.iter().enumerate().filter(|(k, _)| *k != with[0]) {
                        assert!(pua(g) && !inked(g) && advance(g) == advance(c), "frame {k} has a blank of the same advance");
                    }
                    holders.push(with[0]);
                } else {
                    assert!(here.iter().all(|&g| g == c), "spaces and unsupported characters are in every frame");
                }
            }
            // A letter's shards sit next to each other, so this means no frame holds a whole letter.
            assert!(holders.windows(2).all(|w| w[0] != w[1]), "neighbouring shards are always in different frames");
            for k in 0..usize::from(count) {
                let share = holders.iter().filter(|&&h| h == k).count();
                assert!(share * usize::from(count) + usize::from(count) >= holders.len(), "frame {k} gets a fair share");
            }
        }
    }

    #[test]
    fn time_split_snippet_stacks_frames_and_shows_everything_without_script() {
        let r = obscure_split("Hello there", 2);
        assert_eq!(r.html.matches("<div>").count(), 2);
        assert!(r.html.contains("display:grid;") && r.html.contains("requestAnimationFrame") && r.html.contains("prefers-reduced-motion"));
        assert!(r.html.contains(&format!(".{}[data-frame]>div{{opacity:0}}", r.family)));
        assert!(!r.html.contains("data-frame=\"0\">"), "nothing is hidden until the script runs");
        assert!(r.document.contains("<script>"));
        let off = obscure_split("Hello there", 0);
        assert!(off.frames.is_empty() && !off.html.contains("<script"));
    }

    #[test]
    fn time_split_needs_a_one_off_font_made_for_it() {
        let set = FontSet::bundled().unwrap();
        let opts = WebOptions { style: Style::Regular, key: Some("0123-4567-89AB-CDEF-GHJK-MNPQ"), notice: None, frames: 2, reader: None };
        let err = obscure("text", set.get(Style::Regular), &opts, &mut Rng::secure()).unwrap_err();
        assert!(err.to_string().contains("one-off font"), "{err}");
        let too_many = WebOptions { style: Style::Regular, key: None, notice: None, frames: MAX_FRAMES + 1, reader: None };
        assert!(obscure("text", set.get(Style::Regular), &too_many, &mut Rng::secure()).is_err());
        let plain = obscure_split("text", 0);
        assert!(split_frames(&plain.encoded, &plain.font, 2).is_err(), "fonts without blanks can't be split later");
    }

    #[test]
    fn history_rebuilds_the_same_time_split_snippet() {
        let r = obscure_split("Rebuild me, please.", 3);
        assert_eq!(split_frames(&r.encoded, &r.font, 3).unwrap(), r.frames);
        assert_eq!(outputs(&r.family, &r.encoded, &r.frames, &r.font, None, None).html, r.html);
    }
}
