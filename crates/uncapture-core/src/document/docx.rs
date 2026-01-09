//! Reads a .docx into pages: paragraphs with bold/italic/size runs, alignment,
//! indents, spacing and page size, laid out with the template's metrics.
//!
//! Supported: body paragraphs (including table cells, flattened), tabs, line
//! and page breaks, paragraph styles' bold/italic/size, section page size and
//! margins. Not supported: images, headers/footers, footnotes, columns.

use std::collections::HashMap;
use std::io::{Cursor, Read};

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use unicode_normalization::UnicodeNormalization;

use super::{Page, Placed};
use crate::social::is_invisible;
use crate::{Error, FontSet, Result, Style};

const TWIP: f64 = 1.0 / 20.0;
const TAB_STOP: f64 = 36.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default)]
struct RunProps {
    bold: Option<bool>,
    italic: Option<bool>,
    size: Option<f64>,
}

impl RunProps {
    fn over(self, base: RunProps) -> RunProps {
        RunProps { bold: self.bold.or(base.bold), italic: self.italic.or(base.italic), size: self.size.or(base.size) }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct ParaProps {
    align: Option<Align>,
    left: Option<f64>,
    right: Option<f64>,
    first_line: Option<f64>,
    before: Option<f64>,
    after: Option<f64>,
    line: Option<f64>,
}

impl ParaProps {
    fn over(self, base: ParaProps) -> ParaProps {
        ParaProps {
            align: self.align.or(base.align),
            left: self.left.or(base.left),
            right: self.right.or(base.right),
            first_line: self.first_line.or(base.first_line),
            before: self.before.or(base.before),
            after: self.after.or(base.after),
            line: self.line.or(base.line),
        }
    }
}

#[derive(Clone, Debug)]
enum Piece {
    Text(String, RunProps),
    Tab,
    LineBreak,
    PageBreak,
}

#[derive(Clone, Debug, Default)]
struct Paragraph {
    style_id: Option<String>,
    props: ParaProps,
    pieces: Vec<Piece>,
    page_break_before: bool,
}

#[derive(Clone, Copy, Debug)]
struct Section {
    width: f64,
    height: f64,
    top: f64,
    bottom: f64,
    left: f64,
    right: f64,
}

impl Default for Section {
    fn default() -> Self {
        // US Letter with one-inch margins.
        Self { width: 612.0, height: 792.0, top: 72.0, bottom: 72.0, left: 72.0, right: 72.0 }
    }
}

#[derive(Default)]
struct Styles {
    run_default: RunProps,
    para_default: ParaProps,
    run: HashMap<String, RunProps>,
    para: HashMap<String, ParaProps>,
}

pub(crate) fn read(bytes: &[u8], fonts: &FontSet) -> Result<Vec<Page>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| Error::Docx(e.to_string()))?;
    let document = read_entry(&mut zip, "word/document.xml")?
        .ok_or_else(|| Error::Docx("it has no word/document.xml".into()))?;
    let styles = match read_entry(&mut zip, "word/styles.xml")? {
        Some(xml) => parse_styles(&xml)?,
        None => Styles::default(),
    };
    let (paragraphs, section) = parse_document(&document)?;
    Ok(layout(&paragraphs, &styles, section, fonts))
}

fn read_entry(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<Option<String>> {
    let mut file = match zip.by_name(name) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(Error::Docx(e.to_string())),
    };
    let mut xml = String::new();
    file.read_to_string(&mut xml).map_err(|e| Error::Docx(e.to_string()))?;
    Ok(Some(xml))
}

fn attr(e: &BytesStart<'_>, name: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.local_name().as_ref() == name.as_bytes())
        .and_then(|a| a.unescape_value().ok().map(|v| v.into_owned()))
}

fn twips(e: &BytesStart<'_>, name: &str) -> Option<f64> {
    attr(e, name).and_then(|v| v.parse::<f64>().ok()).map(|v| v * TWIP)
}

/// `<w:b/>` and `<w:b w:val="true"/>` mean on; `w:val="0|false|off"` mean off.
fn toggle(e: &BytesStart<'_>) -> bool {
    attr(e, "val").map_or(true, |v| !matches!(v.as_str(), "0" | "false" | "off" | "none"))
}

fn xml_error(e: impl std::fmt::Display) -> Error {
    Error::Docx(format!("its XML is malformed ({e})"))
}

/// Apply a run-property element (`b`, `i`, `sz`) to `props`.
fn run_prop(name: &[u8], e: &BytesStart<'_>, props: &mut RunProps) {
    match name {
        b"b" => props.bold = Some(toggle(e)),
        b"i" => props.italic = Some(toggle(e)),
        b"sz" => props.size = attr(e, "val").and_then(|v| v.parse::<f64>().ok()).map(|half| half / 2.0),
        _ => {}
    }
}

/// Apply a paragraph-property element (`jc`, `ind`, `spacing`) to `props`.
fn para_prop(name: &[u8], e: &BytesStart<'_>, props: &mut ParaProps) {
    match name {
        b"jc" => {
            props.align = Some(match attr(e, "val").as_deref() {
                Some("center") => Align::Center,
                Some("right" | "end") => Align::Right,
                _ => Align::Left,
            })
        }
        b"ind" => {
            props.left = twips(e, "left").or_else(|| twips(e, "start")).or(props.left);
            props.right = twips(e, "right").or_else(|| twips(e, "end")).or(props.right);
            if let Some(first) = twips(e, "firstLine") {
                props.first_line = Some(first);
            }
            if let Some(hanging) = twips(e, "hanging") {
                props.first_line = Some(-hanging);
            }
        }
        b"spacing" => {
            props.before = twips(e, "before").or(props.before);
            props.after = twips(e, "after").or(props.after);
            let auto = attr(e, "lineRule").map_or(true, |r| r == "auto");
            if auto {
                if let Some(line) = attr(e, "line").and_then(|v| v.parse::<f64>().ok()) {
                    props.line = Some(line / 240.0);
                }
            }
        }
        _ => {}
    }
}

fn parse_styles(xml: &str) -> Result<Styles> {
    let mut styles = Styles::default();
    let mut reader = Reader::from_str(xml);
    let mut in_rpr = false;
    let mut in_ppr = false;
    let mut current: Option<(String, bool)> = None; // (id, is_paragraph_style)
    let mut run = RunProps::default();
    let mut para = ParaProps::default();

    loop {
        let event = reader.read_event().map_err(xml_error)?;
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let empty = matches!(event, Event::Empty(_));
                let local = e.local_name();
                match local.as_ref() {
                    b"style" => {
                        let kind = attr(e, "type").unwrap_or_default();
                        current = attr(e, "styleId")
                            .filter(|_| kind == "paragraph" || kind == "character")
                            .map(|id| (id, kind == "paragraph"));
                        run = RunProps::default();
                        para = ParaProps::default();
                    }
                    b"rPr" if !empty => in_rpr = true,
                    b"pPr" if !empty => in_ppr = true,
                    name if in_rpr => run_prop(name, e, &mut run),
                    name if in_ppr => para_prop(name, e, &mut para),
                    _ => {}
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                b"rPr" => in_rpr = false,
                b"pPr" => in_ppr = false,
                b"docDefaults" => {
                    styles.run_default = run;
                    styles.para_default = para;
                    run = RunProps::default();
                    para = ParaProps::default();
                }
                b"style" => {
                    if let Some((id, is_para)) = current.take() {
                        styles.run.insert(id.clone(), run);
                        if is_para {
                            styles.para.insert(id, para);
                        }
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(styles)
}

fn parse_document(xml: &str) -> Result<(Vec<Paragraph>, Section)> {
    let mut reader = Reader::from_str(xml);
    let mut paragraphs = Vec::new();
    let mut section = Section::default();
    let mut para: Option<Paragraph> = None;
    let mut run_props = RunProps::default();
    let (mut in_run, mut in_rpr, mut in_ppr, mut in_text) = (false, false, false, false);

    loop {
        let event = reader.read_event().map_err(xml_error)?;
        let (e, empty) = match &event {
            Event::Start(e) => (Some(e), false),
            Event::Empty(e) => (Some(e), true),
            _ => (None, false),
        };
        if let Some(e) = e {
            let local = e.local_name();
            match local.as_ref() {
                b"p" => {
                    para = Some(Paragraph::default());
                    if empty {
                        paragraphs.extend(para.take());
                    }
                }
                b"pPr" if !empty => in_ppr = true,
                b"pStyle" if in_ppr => {
                    if let Some(p) = para.as_mut() {
                        p.style_id = attr(e, "val");
                    }
                }
                b"pageBreakBefore" if in_ppr => {
                    if let Some(p) = para.as_mut() {
                        p.page_break_before = toggle(e);
                    }
                }
                b"r" if !empty => {
                    in_run = true;
                    run_props = RunProps::default();
                }
                b"rPr" if !empty => in_rpr = true,
                b"t" if in_run && !empty => in_text = true,
                b"tab" if in_run => push(&mut para, Piece::Tab),
                b"br" if in_run => {
                    let piece = if attr(e, "type").as_deref() == Some("page") { Piece::PageBreak } else { Piece::LineBreak };
                    push(&mut para, piece);
                }
                b"cr" if in_run => push(&mut para, Piece::LineBreak),
                b"pgSz" => {
                    section.width = twips(e, "w").unwrap_or(section.width);
                    section.height = twips(e, "h").unwrap_or(section.height);
                }
                b"pgMar" => {
                    section.top = twips(e, "top").map(f64::abs).unwrap_or(section.top);
                    section.bottom = twips(e, "bottom").map(f64::abs).unwrap_or(section.bottom);
                    section.left = twips(e, "left").unwrap_or(section.left);
                    section.right = twips(e, "right").unwrap_or(section.right);
                }
                name if in_run && in_rpr => run_prop(name, e, &mut run_props),
                name if in_ppr && !in_rpr => {
                    if let Some(p) = para.as_mut() {
                        para_prop(name, e, &mut p.props);
                    }
                }
                _ => {}
            }
        }
        match event {
            Event::Text(t) if in_text => {
                let text = t.unescape().map_err(xml_error)?;
                push(&mut para, Piece::Text(text.into_owned(), run_props));
            }
            Event::End(e) => match e.local_name().as_ref() {
                b"p" => paragraphs.extend(para.take()),
                b"pPr" => in_ppr = false,
                b"r" => in_run = false,
                b"rPr" => in_rpr = false,
                b"t" => in_text = false,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    Ok((paragraphs, section))
}

fn push(para: &mut Option<Paragraph>, piece: Piece) {
    if let Some(p) = para.as_mut() {
        p.pieces.push(piece);
    }
}

/// One character ready for line breaking.
#[derive(Clone, Copy)]
struct Item {
    ch: char,
    style: Style,
    size: f64,
    width: f64,
}

enum Token {
    Char(Item),
    Tab(f64),
    LineBreak,
    PageBreak,
}

struct Layout<'a> {
    fonts: &'a FontSet,
    section: Section,
    pages: Vec<Page>,
    glyphs: Vec<Placed>,
    /// Distance from the top margin to the top of the next line.
    cursor: f64,
}

impl<'a> Layout<'a> {
    fn text_height(&self) -> f64 {
        self.section.height - self.section.top - self.section.bottom
    }

    fn new_page(&mut self) {
        let s = self.section;
        self.pages.push(Page {
            media_box: [0.0, 0.0, s.width, s.height],
            rotate: 0,
            glyphs: std::mem::take(&mut self.glyphs),
        });
        self.cursor = 0.0;
    }

    fn width_of(&self, ch: char, style: Style, size: f64) -> f64 {
        self.fonts.get(style).advance_em(ch).unwrap_or(0.5) * size
    }

    /// Place one line. `x0` is the left edge of the line's box, `avail` its width.
    fn emit(&mut self, items: &[Item], x0: f64, avail: f64, align: Align, line_spacing: f64, default_size: f64) {
        let max_size = items.iter().map(|i| i.size).fold(0.0, f64::max).max(if items.is_empty() { default_size } else { 0.0 });
        let height = max_size * 1.15 * line_spacing;
        if self.cursor > 0.0 && self.cursor + height > self.text_height() {
            self.new_page();
        }
        let trimmed = items.iter().rposition(|i| i.ch != ' ').map_or(0, |p| p + 1);
        let line_width: f64 = items[..trimmed].iter().map(|i| i.width).sum();
        let shift = match align {
            Align::Left => 0.0,
            Align::Center => ((avail - line_width) / 2.0).max(0.0),
            Align::Right => (avail - line_width).max(0.0),
        };
        let baseline = self.section.height - self.section.top - self.cursor - max_size * 0.905;
        let mut x = x0 + shift;
        for item in &items[..trimmed] {
            if item.ch != ' ' {
                self.glyphs.push(Placed {
                    ch: item.ch,
                    style: item.style,
                    matrix: [1.0, 0.0, 0.0, 1.0, x, baseline],
                    size: item.size,
                    dx: 0.0,
                    width_em: None,
                });
            }
            x += item.width;
        }
        self.cursor += height;
    }
}

fn layout(paragraphs: &[Paragraph], styles: &Styles, section: Section, fonts: &FontSet) -> Vec<Page> {
    let mut l = Layout { fonts, section, pages: Vec::new(), glyphs: Vec::new(), cursor: 0.0 };
    let text_width = section.width - section.left - section.right;
    let base_run = styles.run_default;
    let default_size = base_run.size.unwrap_or(12.0);

    for para in paragraphs {
        let style_run = para.style_id.as_ref().and_then(|id| styles.run.get(id)).copied().unwrap_or_default();
        let style_para = para.style_id.as_ref().and_then(|id| styles.para.get(id)).copied().unwrap_or_default();
        let props = para.props.over(style_para).over(styles.para_default);
        let run_base = style_run.over(base_run);
        let left = props.left.unwrap_or(0.0);
        let right = props.right.unwrap_or(0.0);
        let first = props.first_line.unwrap_or(0.0);
        let spacing = props.line.unwrap_or(1.0).clamp(0.5, 4.0);
        let align = props.align.unwrap_or_default();

        if para.page_break_before && l.cursor > 0.0 {
            l.new_page();
        }
        if l.cursor > 0.0 {
            l.cursor += props.before.unwrap_or(0.0);
        }

        // Tokenise.
        let mut tokens = Vec::new();
        for piece in &para.pieces {
            match piece {
                Piece::Text(text, run) => {
                    let run = run.over(run_base);
                    let style = Style::from_flags(run.bold.unwrap_or(false), run.italic.unwrap_or(false));
                    let size = run.size.unwrap_or(default_size).clamp(4.0, 144.0);
                    for ch in text.nfc() {
                        if is_invisible(ch) || (ch.is_control() && ch != '\t') {
                            continue;
                        }
                        let ch = if ch.is_whitespace() { ' ' } else { ch };
                        tokens.push(Token::Char(Item { ch, style, size, width: l.width_of(ch, style, size) }));
                    }
                }
                Piece::Tab => tokens.push(Token::Tab(default_size)),
                Piece::LineBreak => tokens.push(Token::LineBreak),
                Piece::PageBreak => tokens.push(Token::PageBreak),
            }
        }

        // Greedy line breaking at spaces.
        let mut line: Vec<Item> = Vec::new();
        let mut first_line = true;
        let line_box = |first_line: bool| {
            let indent = left + if first_line { first } else { 0.0 };
            (section.left + indent, (text_width - indent - right).max(36.0))
        };
        let mut width = 0.0;
        let mut i = 0;
        while i < tokens.len() {
            let (x0, avail) = line_box(first_line);
            match &tokens[i] {
                Token::LineBreak | Token::PageBreak => {
                    l.emit(&line, x0, avail, align, spacing, default_size);
                    line.clear();
                    width = 0.0;
                    first_line = false;
                    if matches!(tokens[i], Token::PageBreak) {
                        l.new_page();
                    }
                    i += 1;
                }
                Token::Tab(size) => {
                    let next = ((width / TAB_STOP).floor() + 1.0) * TAB_STOP;
                    let pad = next - width;
                    line.push(Item { ch: ' ', style: Style::Regular, size: *size, width: pad });
                    width = next;
                    i += 1;
                }
                Token::Char(item) if item.ch == ' ' => {
                    line.push(*item);
                    width += item.width;
                    i += 1;
                }
                Token::Char(_) => {
                    // Measure the next word.
                    let mut j = i;
                    let mut word_width = 0.0;
                    while let Some(Token::Char(item)) = tokens.get(j) {
                        if item.ch == ' ' {
                            break;
                        }
                        word_width += item.width;
                        j += 1;
                    }
                    let fits = width + word_width <= avail + 0.01;
                    let has_content = line.iter().any(|it| it.ch != ' ');
                    if !fits && has_content {
                        l.emit(&line, x0, avail, align, spacing, default_size);
                        line.clear();
                        width = 0.0;
                        first_line = false;
                        continue;
                    }
                    for token in &tokens[i..j] {
                        let Token::Char(item) = token else { unreachable!() };
                        if width + item.width > avail && line.iter().any(|it| it.ch != ' ') {
                            // A word longer than the line: break it.
                            let (x0, avail) = line_box(first_line);
                            l.emit(&line, x0, avail, align, spacing, default_size);
                            line.clear();
                            width = 0.0;
                            first_line = false;
                        }
                        line.push(*item);
                        width += item.width;
                    }
                    i = j;
                }
            }
        }
        let (x0, avail) = line_box(first_line);
        l.emit(&line, x0, avail, align, spacing, default_size);
        l.cursor += props.after.unwrap_or(0.0);
    }
    if !l.glyphs.is_empty() || l.pages.is_empty() {
        l.new_page();
    }
    l.pages
}
