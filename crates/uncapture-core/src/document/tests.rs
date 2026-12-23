use std::io::{Cursor, Write};

use lopdf::{dictionary, Document, Object, Stream};

use super::*;

fn docx(body: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    zip.start_file("word/document.xml", opts).unwrap();
    write!(
        zip,
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}
<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>
</w:body></w:document>"#
    )
    .unwrap();
    zip.start_file("word/styles.xml", opts).unwrap();
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="24"/></w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:styleId="Heading1"><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style>
</w:styles>"#,
    )
    .unwrap();
    zip.finish().unwrap().into_inner()
}

fn simple_pdf(text: &str) -> Vec<u8> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
    let content = format!("BT /F1 24 Tf 72 700 Td ({text}) Tj ET");
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
    let page = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Contents" => content_id,
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn extracted(pdf: &[u8]) -> String {
    pdf_extract::extract_text_from_mem(pdf).expect("protected PDF is readable")
}

fn private_use_count(text: &str) -> usize {
    text.chars().filter(|c| ('\u{E000}'..='\u{F8FF}').contains(c)).count()
}

#[test]
fn keeps_and_obscures_other_alphabets() {
    let fonts = FontSet::bundled().unwrap();
    let body = r#"<w:p><w:r><w:t>Сценарій: Ніч на кухні. Η νύχτα.</w:t></w:r></w:p>"#;
    let protected = protect(&docx(body), "script.docx", &fonts, &DocumentOptions::default(), &mut Rng::secure()).unwrap();
    assert_eq!(protected.summary.dropped, 0, "nothing is left out of the PDF");
    assert_eq!(protected.summary.obscured, protected.summary.characters);
    let text = extracted(&protected.pdf);
    assert!(!text.contains(|c: char| ('\u{370}'..='\u{52F}').contains(&c)), "{text}");
}

#[test]
fn protects_a_word_document() {
    let fonts = FontSet::bundled().unwrap();
    let body = r#"
<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:jc w:val="center"/></w:pPr><w:r><w:t>Confidential Screenplay</w:t></w:r></w:p>
<w:p><w:r><w:t xml:space="preserve">INT. KITCHEN - NIGHT. </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>Rain hammers the window.</w:t></w:r></w:p>
<w:p><w:r><w:t>Page two starts here.</w:t><w:br w:type="page"/><w:t>Second page text &amp; more.</w:t></w:r></w:p>"#;
    let protected = protect(&docx(body), "script.docx", &fonts, &DocumentOptions::default(), &mut Rng::secure()).unwrap();
    let s = &protected.summary;
    assert_eq!(s.kind, SourceKind::Docx);
    assert_eq!(s.pages, 2);
    assert_eq!(s.dropped, 0);
    assert_eq!(s.obscured, s.characters);
    assert!(s.characters > 60);

    let text = extracted(&protected.pdf);
    for word in ["Confidential", "Screenplay", "KITCHEN", "Rain", "window", "Second"] {
        assert!(!text.contains(word), "{word} leaked into extracted text");
    }
    assert!(private_use_count(&text) >= s.obscured, "every drawn character extracts as a private-use symbol");
}

#[test]
fn protects_a_pdf() {
    let fonts = FontSet::bundled().unwrap();
    let source = simple_pdf("Hello World from UnCapture");
    assert!(extracted(&source).contains("Hello World"));

    let protected = protect(&source, "hello.pdf", &fonts, &DocumentOptions::default(), &mut Rng::secure()).unwrap();
    assert_eq!(protected.summary.kind, SourceKind::Pdf);
    assert_eq!(protected.summary.pages, 1);
    assert_eq!(protected.summary.characters, "HelloWorldfromUnCapture".len());
    let text = extracted(&protected.pdf);
    assert!(!text.contains("Hello") && !text.contains("World"));
    // Two or three shards per character, each with its own private-use code point.
    assert!(private_use_count(&text) >= 2 * protected.summary.obscured - 2);
    // The only readable text is the rights line.
    let without_rights = text.replace(crate::mark::RIGHTS_TEXT, "");
    assert!(!without_rights.chars().any(|c| c.is_ascii_alphabetic()), "{without_rights:?}");
    assert!(text.contains("Text and data mining reserved"), "rights line is extractable");
    let raw = String::from_utf8_lossy(&protected.pdf);
    assert!(raw.contains("<tdm:reservation>1</tdm:reservation>"), "XMP reservation is present and uncompressed");
}

#[test]
fn without_decoys_or_shuffle_output_is_still_obscured() {
    let fonts = FontSet::bundled().unwrap();
    let options = DocumentOptions { decoys: false, shuffle: false, rights_line: false };
    let protected = protect(&simple_pdf("Plain words"), "a.pdf", &fonts, &options, &mut Rng::secure()).unwrap();
    let text = extracted(&protected.pdf);
    assert!(!text.contains("Plain"));
    // No decoys and no rights line: nothing but private-use symbols and whitespace.
    assert!(text.chars().all(|c| c.is_whitespace() || ('\u{E000}'..='\u{F8FF}').contains(&c)), "{text:?}");
}

#[test]
fn rejects_unsupported_files() {
    let fonts = FontSet::bundled().unwrap();
    let mut rng = Rng::secure();
    let opts = DocumentOptions::default();
    let err = |bytes: &[u8], name: &str| protect(bytes, name, &fonts, &opts, &mut Rng::secure()).err().unwrap().to_string();
    assert!(err(b"\xD0\xCF\x11\xE0", "old.doc").contains(".doc"));
    assert!(err(b"hello", "notes.txt").contains("isn't a PDF"));
    assert!(err(b"%PDF-1.4 garbage", "broken.pdf").contains("PDF"));
    let empty = docx("<w:p/>");
    assert!(protect(&empty, "empty.docx", &fonts, &opts, &mut rng).is_err());
}

#[test]
fn matrix_multiply_composes_translation() {
    let scale = [2.0, 0.0, 0.0, 2.0, 0.0, 0.0];
    let shift = [1.0, 0.0, 0.0, 1.0, 10.0, 20.0];
    assert_eq!(multiply(scale, shift), [2.0, 0.0, 0.0, 2.0, 10.0, 20.0]);
    assert_eq!(multiply(shift, scale), [2.0, 0.0, 0.0, 2.0, 20.0, 40.0]);
}

#[test]
fn decoys_and_shuffle_still_work_as_extras() {
    let fonts = FontSet::bundled().unwrap();
    let options = DocumentOptions { decoys: true, shuffle: true, rights_line: true };
    let protected = protect(&simple_pdf("Hello World from UnCapture"), "a.pdf", &fonts, &options, &mut Rng::secure()).unwrap();
    let text = extracted(&protected.pdf);
    assert!(!text.contains("Hello") && !text.contains("World"));
    assert!(private_use_count(&text) >= protected.summary.obscured);
}

#[test]
fn options_default_to_shards_with_a_rights_line() {
    let d = DocumentOptions::default();
    assert!(d.rights_line && !d.decoys && !d.shuffle);
    // Settings saved before rightsLine existed still load.
    let old: DocumentOptions = serde_json::from_str(r#"{"decoys":true,"shuffle":false}"#).unwrap();
    assert!(old.decoys && !old.shuffle && old.rights_line);
}
