//! Writes the protected PDF.
//!
//! Each style gets its own Shards font (see [`crate::font::shards`]),
//! embedded as a CIDFontType2 with an Identity encoding, so the content
//! stream holds glyph ids rather than characters. Every character is drawn as
//! its two or three shards at the character's position; the ToUnicode map
//! points each shard at its own private-use code point, so text extraction
//! yields symbols with no one-to-one link to letters. Each page can carry a
//! visible rights line, and the file carries a TDMRep reservation in its XMP
//! metadata. Shuffled drawing order and invisible decoy words are optional
//! extras: extractors that sort by position undo the first, and a filter on
//! render mode removes the second.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};

use super::{multiply, DocumentOptions, Page};
use crate::font::shards::{Key, DEFAULT_HOMOPHONES, DEFAULT_PATTERNS};
use crate::font::{ShardFont, ShardPlanner};
use crate::{keys, mark, Error, FontSet, Result, Rng, Style};

const XMP: &str = "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?><x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" \
xmlns:tdm=\"http://www.w3.org/ns/tdmrep/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><tdm:reservation>1</tdm:reservation>\
<dc:rights><rdf:Alt><rdf:li xml:lang=\"x-default\">RIGHTS</rdf:li></rdf:Alt></dc:rights></rdf:Description></rdf:RDF>\
</x:xmpmeta><?xpacket end=\"r\"?>";

/// A character's style and the shards that draw it (`None`: the template can't draw it).
type Planned = Option<(Style, Vec<Key>)>;

pub(crate) struct Stats {
    pub characters: usize,
    pub obscured: usize,
    pub dropped: usize,
}

enum Op {
    Glyph(usize),
    Decoy { text: String, size: f64, x: f64, y: f64 },
}

pub(crate) fn write(pages: &[Page], fonts: &FontSet, options: &DocumentOptions, rng: &mut Rng) -> Result<(Vec<u8>, Stats)> {
    // Plan every character's shards, one planner (and font) per resolved style.
    let mut planners: BTreeMap<Style, ShardPlanner<'_>> = BTreeMap::new();
    let mut stats = Stats { characters: 0, obscured: 0, dropped: 0 };
    let mut plans: Vec<Vec<Planned>> = Vec::with_capacity(pages.len());
    for page in pages {
        let mut page_plan = Vec::with_capacity(page.glyphs.len());
        for glyph in &page.glyphs {
            stats.characters += 1;
            let style = fonts.resolve(glyph.style);
            let planner = planners.entry(style).or_insert_with(|| ShardPlanner::new(fonts.get(style), DEFAULT_PATTERNS, DEFAULT_HOMOPHONES));
            match planner.plan(glyph.ch, rng) {
                Some(keys) => {
                    stats.obscured += 1;
                    page_plan.push(Some((style, keys)));
                }
                None => {
                    stats.dropped += 1;
                    page_plan.push(None);
                }
            }
        }
        plans.push(page_plan);
    }
    planners.retain(|_, p| !p.is_empty());
    if planners.is_empty() {
        return Err(Error::Input("None of the text can be drawn with the template font.".into()));
    }

    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();

    let mut font_names: BTreeMap<Style, String> = BTreeMap::new();
    let mut cipher: BTreeMap<Style, ShardFont> = BTreeMap::new();
    let mut font_dict = Dictionary::new();
    for (i, (style, planner)) in planners.into_iter().enumerate() {
        let font = planner.build(keys::random_family(rng), style, &HashSet::new(), false, rng)?;
        let name = format!("C{i}");
        let id = embed_font(&mut doc, &font, rng);
        font_dict.set(name.as_bytes(), Object::Reference(id));
        font_names.insert(style, name);
        cipher.insert(style, font);
    }
    let decoy_font = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
        "Encoding" => "WinAnsiEncoding",
    });
    font_dict.set("D", Object::Reference(decoy_font));
    let resources_id = doc.add_object(dictionary! { "Font" => font_dict });

    let mut kids = Vec::with_capacity(pages.len());
    for (page, plan) in pages.iter().zip(&plans) {
        let content = page_content(page, plan, &cipher, &font_names, options, rng);
        let mut stream = Stream::new(Dictionary::new(), content.into_bytes());
        let _ = stream.compress();
        let content_id = doc.add_object(stream);
        let mut dict = dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => page.media_box.iter().map(|&v| Object::Real(v as f32)).collect::<Vec<_>>(),
            "Contents" => content_id,
            "Resources" => resources_id,
        };
        if page.rotate % 360 != 0 {
            dict.set("Rotate", page.rotate);
        }
        kids.push(Object::Reference(doc.add_object(dict)));
    }
    let count = kids.len() as i64;
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count }),
    );
    // XMP stays uncompressed so crawlers and tools can find the reservation.
    let metadata = doc.add_object(Stream::new(
        dictionary! { "Type" => "Metadata", "Subtype" => "XML" },
        XMP.replace("RIGHTS", mark::RIGHTS_TEXT).into_bytes(),
    ));
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id, "Metadata" => metadata });
    let info = doc.add_object(dictionary! {
        "Producer" => Object::string_literal("UnCapture"),
        "Creator" => Object::string_literal("UnCapture"),
        "Subject" => Object::string_literal(mark::RIGHTS_TEXT),
        "Keywords" => Object::string_literal("no-ai, noai, tdm-reservation"),
    });
    doc.trailer.set("Root", catalog);
    doc.trailer.set("Info", info);

    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(|e| Error::Pdf(format!("writing failed ({e})")))?;
    Ok((out, stats))
}

fn embed_font(doc: &mut Document, font: &ShardFont, rng: &mut Rng) -> ObjectId {
    let k = 1000.0 / f64::from(font.units_per_em);
    let scale = |v: i16| (f64::from(v) * k).round() as i64;
    let tag: String = (0..6).map(|_| (b'A' + rng.below(26) as u8) as char).collect();
    let base_font = format!("{tag}+{}", font.family);

    let mut file = Stream::new(dictionary! { "Length1" => font.bytes.len() as i64 }, font.bytes.clone());
    let _ = file.compress();
    let file_id = doc.add_object(file);

    let flags = 4 | if font.style.is_italic() { 64 } else { 0 };
    let descriptor = doc.add_object(dictionary! {
        "Type" => "FontDescriptor",
        "FontName" => base_font.as_str(),
        "Flags" => flags,
        "FontBBox" => font.bbox.iter().map(|&v| Object::Integer(scale(v))).collect::<Vec<_>>(),
        "ItalicAngle" => Object::Real(font.italic_angle),
        "Ascent" => scale(font.ascender),
        "Descent" => scale(font.descender),
        "CapHeight" => scale(font.cap_height),
        "StemV" => if font.style.is_bold() { 140 } else { 80 },
        "FontFile2" => file_id,
    });

    let widths: Vec<Object> = font.advances.iter().map(|&a| Object::Integer((f64::from(a) * k).round() as i64)).collect();
    let cid_font = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "CIDFontType2",
        "BaseFont" => base_font.as_str(),
        "CIDSystemInfo" => dictionary! {
            "Registry" => Object::string_literal("Adobe"),
            "Ordering" => Object::string_literal("Identity"),
            "Supplement" => 0,
        },
        "FontDescriptor" => descriptor,
        "CIDToGIDMap" => "Identity",
        "W" => vec![Object::Integer(0), Object::Array(widths)],
    });

    let mut to_unicode = Stream::new(Dictionary::new(), to_unicode_cmap(font).into_bytes());
    let _ = to_unicode.compress();
    let to_unicode_id = doc.add_object(to_unicode);

    doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type0",
        "BaseFont" => base_font.as_str(),
        "Encoding" => "Identity-H",
        "DescendantFonts" => vec![Object::Reference(cid_font)],
        "ToUnicode" => to_unicode_id,
    })
}

/// Maps every glyph to its private-use alias, so copied text is symbols.
fn to_unicode_cmap(font: &ShardFont) -> String {
    let entries: Vec<(usize, char)> =
        font.alias_of_gid.iter().enumerate().filter_map(|(gid, alias)| alias.map(|a| (gid, a))).collect();
    let mut s = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    for chunk in entries.chunks(100) {
        let _ = writeln!(s, "{} beginbfchar", chunk.len());
        for (gid, alias) in chunk {
            let _ = writeln!(s, "<{gid:04X}> <{:04X}>", *alias as u32);
        }
        s.push_str("endbfchar\n");
    }
    s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    s
}

fn num(v: f64) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_string() }
}

/// PDF literal string body for plain ASCII text.
fn literal(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii() && !c.is_ascii_control())
        .flat_map(|c| match c {
            '(' | ')' | '\\' => vec!['\\', c],
            _ => vec![c],
        })
        .collect()
}

fn page_content(
    page: &Page,
    plan: &[Planned],
    cipher: &BTreeMap<Style, ShardFont>,
    names: &BTreeMap<Style, String>,
    options: &DocumentOptions,
    rng: &mut Rng,
) -> String {
    let mut ops: Vec<Op> = (0..page.glyphs.len()).map(Op::Glyph).collect();
    if options.shuffle {
        rng.shuffle(&mut ops);
    }
    if options.decoys && !page.glyphs.is_empty() {
        let mut sizes: Vec<f64> = page.glyphs.iter().map(|g| g.size.abs() * g.matrix[3].abs().max(g.matrix[0].abs())).collect();
        sizes.sort_by(f64::total_cmp);
        let typical = sizes[sizes.len() / 2].clamp(6.0, 24.0);
        let [x0, y0, x1, y1] = page.media_box;
        let count = page.glyphs.len() / 6 + 6;
        for _ in 0..count {
            let words: Vec<String> = (0..rng.between(1, 4)).map(|_| decoy_word(rng)).collect();
            let decoy = Op::Decoy {
                text: words.join(" "),
                size: typical,
                x: x0 + (x1 - x0) * f64::from(rng.below(1000)) / 1000.0,
                y: y0 + (y1 - y0) * f64::from(rng.below(1000)) / 1000.0,
            };
            let at = rng.index(ops.len() + 1);
            ops.insert(at, decoy);
        }
    }

    let mut s = String::with_capacity(page.glyphs.len() * 48);
    s.push_str("BT\n0 g\n");
    let mut current_font: Option<&str> = None;
    let mut invisible = false;
    for op in ops {
        match op {
            Op::Glyph(index) => {
                let g = &page.glyphs[index];
                let Some((style, keys)) = &plan[index] else { continue };
                let (Some(font), Some(name)) = (cipher.get(style), names.get(style)) else { continue };
                let gids = font.gids(keys);
                if gids.is_empty() {
                    continue;
                }
                if invisible {
                    s.push_str("0 Tr\n");
                    invisible = false;
                }
                if current_font != Some(name.as_str()) {
                    let _ = writeln!(s, "/{name} 1 Tf");
                    current_font = Some(name.as_str());
                }
                let natural = f64::from(font.char_advance(g.ch).unwrap_or(0)) / f64::from(font.units_per_em);
                let stretch = match g.width_em {
                    Some(w) if natural > 0.0 => (w / natural).clamp(0.5, 2.0),
                    _ => 1.0,
                };
                let glyph_space = [g.size * stretch, 0.0, 0.0, g.size, g.dx * g.size, 0.0];
                let m = multiply(glyph_space, g.matrix);
                let hex: String = gids.iter().map(|gid| format!("{gid:04X}")).collect();
                let _ = writeln!(
                    s,
                    "{} {} {} {} {} {} Tm <{hex}> Tj",
                    num(m[0]),
                    num(m[1]),
                    num(m[2]),
                    num(m[3]),
                    num(m[4]),
                    num(m[5])
                );
            }
            Op::Decoy { text, size, x, y } => {
                if !invisible {
                    s.push_str("3 Tr\n");
                    invisible = true;
                }
                if current_font != Some("D") {
                    s.push_str("/D 1 Tf\n");
                    current_font = Some("D");
                }
                // Decoys are ASCII letters and spaces only, so the literal needs no escaping.
                let _ = writeln!(s, "{} 0 0 {} {} {} Tm ({text}) Tj", num(size), num(size), num(x), num(y));
            }
        }
    }
    s.push_str("ET\n");
    if options.rights_line {
        let [x0, y0, ..] = page.media_box;
        let _ = writeln!(s, "BT\n0 Tr\n0.45 g\n/D 6 Tf\n1 0 0 1 {} {} Tm ({}) Tj\nET", num(x0 + 18.0), num(y0 + 10.0), literal(mark::RIGHTS_TEXT));
    }
    s
}

fn decoy_word(rng: &mut Rng) -> String {
    const LETTERS: &[u8] = b"etaoinshrdlucmfwypvbgkqjxz";
    let len = rng.between(2, 9);
    (0..len)
        .map(|_| {
            // Skew towards common letters so decoys look like plausible text.
            let pool = rng.between(8, 26) as usize;
            LETTERS[rng.index(pool)] as char
        })
        .collect()
}
