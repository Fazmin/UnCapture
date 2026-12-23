//! Social mode: plain-text perturbation that still displays normally.
//!
//! Three independent layers, each optional:
//!
//! 1. **Lookalikes**: some Latin letters become Cyrillic or Greek letters that
//!    render identically (`a` → `а`).
//! 2. **Invisible joiners**: zero-width characters between letters break up
//!    words for anything that tokenises the raw text.
//! 3. **Reversed chunks**: runs of 2–4 letters are stored back to front inside
//!    an isolated right-to-left override (`LRI RLO … PDF PDI`). The bidi
//!    algorithm draws them in the right order; a scraper reading the stored
//!    order gets them backwards.

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

use crate::{check_text, Result, Rng};

pub const LRI: char = '\u{2066}';
pub const RLO: char = '\u{202E}';
pub const PDF: char = '\u{202C}';
pub const PDI: char = '\u{2069}';

/// Invisible characters placed between letters. All are default-ignorable,
/// so every renderer draws nothing for them.
pub const ZERO_WIDTH: [char; 5] = ['\u{200C}', '\u{200D}', '\u{2060}', '\u{2063}', '\u{034F}'];

const MIN_CHUNK: usize = 2;
const MAX_CHUNK: usize = 4;
const MAX_ZW_PER_GAP: i32 = 3;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct SocialOptions {
    pub lookalikes: bool,
    pub joiners: bool,
    pub reorder: bool,
}

impl Default for SocialOptions {
    fn default() -> Self {
        Self { lookalikes: true, joiners: true, reorder: true }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct SocialResult {
    /// The text to paste. Displays like the input.
    pub text: String,
    /// What a scraper reading the raw characters sees (invisible characters removed).
    pub scraped: String,
    /// Visible characters in the input.
    pub characters: usize,
    /// Visible characters whose stored form differs from what is shown.
    pub scrambled: usize,
}

/// Lookalikes for a Latin letter. Every entry renders like the key in common fonts.
fn lookalikes(c: char) -> &'static [char] {
    match c {
        'a' => &['\u{0430}'],
        'c' => &['\u{0441}', '\u{03F2}'],
        'e' => &['\u{0435}'],
        'i' => &['\u{0456}'],
        'j' => &['\u{0458}'],
        'o' => &['\u{043E}', '\u{03BF}'],
        'p' => &['\u{0440}'],
        's' => &['\u{0455}'],
        'x' => &['\u{0445}'],
        'y' => &['\u{0443}'],
        'A' => &['\u{0410}', '\u{0391}'],
        'B' => &['\u{0412}', '\u{0392}'],
        'C' => &['\u{0421}', '\u{03F9}'],
        'E' => &['\u{0415}', '\u{0395}'],
        'H' => &['\u{041D}', '\u{0397}'],
        'I' => &['\u{0406}', '\u{0399}'],
        'J' => &['\u{0408}'],
        'K' => &['\u{041A}', '\u{039A}'],
        'M' => &['\u{041C}', '\u{039C}'],
        'N' => &['\u{039D}'],
        'O' => &['\u{041E}', '\u{039F}'],
        'P' => &['\u{0420}', '\u{03A1}'],
        'S' => &['\u{0405}'],
        'T' => &['\u{0422}', '\u{03A4}'],
        'X' => &['\u{0425}', '\u{03A7}'],
        'Y' => &['\u{04AE}', '\u{03A5}'],
        'Z' => &['\u{0396}'],
        _ => &[],
    }
}

const LOOKALIKE_SOURCES: &str = "acoeijpsxyABCEHIJKMNOPSTXYZ";

/// The Latin letter a lookalike stands for, if `c` is one.
fn original_of(c: char) -> Option<char> {
    LOOKALIKE_SOURCES.chars().find(|&latin| lookalikes(latin).contains(&c))
}

/// Characters this module inserts that are invisible when rendered.
pub fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{034F}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

fn single_char(g: &str) -> Option<char> {
    let mut it = g.chars();
    let c = it.next()?;
    it.next().is_none().then_some(c)
}

/// A grapheme in a script with simple left-to-right shaping, where invisible
/// joiners and reordering are safe.
fn is_simple(g: &str) -> bool {
    let Some(c) = single_char(g) else { return false };
    if c.is_ascii_alphanumeric() || c.is_ascii_punctuation() {
        return true;
    }
    let code = c as u32;
    let in_script = matches!(code,
        0x00C0..=0x024F      // Latin-1 letters, Latin Extended A/B
        | 0x1E00..=0x1EFF    // Latin Extended Additional
        | 0x0370..=0x03FF    // Greek
        | 0x0400..=0x04FF    // Cyrillic
        | 0x0531..=0x058F    // Armenian
        | 0x13A0..=0x13FF);  // Cherokee
    in_script && c.is_alphanumeric()
}

/// Simple graphemes that may be reversed. Bracket pairs are excluded because
/// the bidi algorithm mirrors them inside a right-to-left run.
fn is_swappable(g: &str) -> bool {
    is_simple(g) && !matches!(g, "(" | ")" | "<" | ">" | "[" | "]" | "{" | "}")
}

/// Obscure `text` for plain-text destinations.
pub fn obscure(text: &str, options: &SocialOptions, rng: &mut Rng) -> Result<SocialResult> {
    check_text(text)?;
    let graphemes: Vec<&str> = text.graphemes(true).collect();
    let n = graphemes.len();
    let mut changed = vec![false; n];

    let shown: Vec<String> = graphemes
        .iter()
        .enumerate()
        .map(|(i, g)| match single_char(g).map(lookalikes) {
            Some(options_for) if options.lookalikes && !options_for.is_empty() => {
                changed[i] = true;
                rng.pick(options_for).to_string()
            }
            _ => (*g).to_string(),
        })
        .collect();

    // gap[i] sits between grapheme i-1 and i.
    let mut gap = vec![String::new(); n];
    if options.joiners {
        for i in 1..n {
            if is_simple(graphemes[i - 1]) && is_simple(graphemes[i]) {
                for _ in 0..rng.between(1, MAX_ZW_PER_GAP) {
                    gap[i].push(*rng.pick(&ZERO_WIDTH));
                }
                changed[i] = true;
            }
        }
    }

    let mut out = String::with_capacity(text.len() * 3);
    let mut i = 0;
    while i < n {
        if !options.reorder || !is_swappable(graphemes[i]) {
            out.push_str(&gap[i]);
            out.push_str(&shown[i]);
            i += 1;
            continue;
        }
        let mut end = i;
        while end < n && is_swappable(graphemes[end]) {
            end += 1;
        }
        while i < end {
            let remaining = end - i;
            let mut len = (rng.between(MIN_CHUNK as i32, MAX_CHUNK as i32) as usize).min(remaining);
            // Never strand a single letter at the end of a run.
            if remaining - len == 1 {
                len = remaining;
            }
            if len < MIN_CHUNK {
                out.push_str(&gap[i]);
                out.push_str(&shown[i]);
            } else {
                out.push_str(&gap[i]);
                out.push(LRI);
                out.push(RLO);
                for t in (i..i + len).rev() {
                    out.push_str(&shown[t]);
                    changed[t] = true;
                    if t > i {
                        out.push_str(&gap[t]);
                    }
                }
                out.push(PDF);
                out.push(PDI);
            }
            i += len;
        }
    }

    let visible = |g: &str| !g.chars().all(|c| c.is_whitespace() || is_invisible(c));
    let characters = graphemes.iter().filter(|g| visible(g)).count();
    let scrambled = (0..n).filter(|&i| changed[i] && visible(graphemes[i])).count();
    Ok(SocialResult { scraped: scraped_view(&out), text: out, characters, scrambled })
}

/// The stored character order with invisible characters removed: what a
/// scraper that copies the raw text actually gets.
pub fn scraped_view(text: &str) -> String {
    text.chars().filter(|&c| !is_invisible(c)).collect()
}

/// Best-effort recovery of text produced by [`obscure`]. Used by the tests to
/// prove the transformation is lossless for people (and as a reminder that
/// this mode is a deterrent, not encryption).
pub fn reveal(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == LRI && chars.get(i + 1) == Some(&RLO) {
            let start = i + 2;
            if let Some(len) = chars[start..].iter().position(|&c| c == PDF) {
                let chunk: String = chars[start..start + len].iter().rev().filter(|c| !is_invisible(**c)).collect();
                out.push_str(&chunk);
                i = start + len + 1;
                if chars.get(i) == Some(&PDI) {
                    i += 1;
                }
                continue;
            }
        }
        if !is_invisible(chars[i]) {
            out.push(chars[i]);
        }
        i += 1;
    }
    out.chars().map(|c| original_of(c).unwrap_or(c)).collect()
}

/// Restores text that went through [`obscure`], for the other modes, or `None`
/// when the text shows no sign of it.
///
/// Social output is easy to paste somewhere else by mistake, because Social
/// copies it to the clipboard. In Web page mode its bidi controls reorder the
/// shards (letters come out jumbled), and its lookalikes aren't in the cipher
/// font. Unlike [`reveal`], this changes as little as it can. It only runs
/// when the text has reversed chunks, joiners between letters, or words that
/// mix Latin letters with lookalikes. It removes only the joiners that sit
/// between simple letters, so emoji sequences keep theirs. It maps lookalikes
/// back only in words made entirely of Latin letters and lookalikes, so real
/// Greek or Cyrillic words, which use other letters of their script, stay as
/// they are. A word made only of lookalikes ("а", "оса") could be either, so it
/// follows the text: it stays when the text is mostly Greek or Cyrillic.
pub fn unscramble(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let simple = |c: char| is_simple(c.encode_utf8(&mut [0; 4]));
    let reversed = chars.windows(2).any(|w| w == [LRI, RLO]);
    let joiner_between_letters = (0..chars.len()).any(|i| {
        ZERO_WIDTH.contains(&chars[i])
            && i > 0
            && simple(chars[i - 1])
            && chars[i + 1..].iter().find(|c| !ZERO_WIDTH.contains(c)).is_some_and(|&c| simple(c))
    });
    let mixed_word = words(text).any(|w| w.chars().any(|c| c.is_ascii_alphabetic()) && w.chars().any(|c| original_of(c).is_some()));
    if !(reversed || joiner_between_letters || mixed_word) {
        return None;
    }

    // Undo reversed chunks and drop the joiners Social put between letters.
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == LRI && chars.get(i + 1) == Some(&RLO) {
            let start = i + 2;
            if let Some(len) = chars[start..].iter().position(|&c| c == PDF) {
                out.extend(chars[start..start + len].iter().rev().filter(|c| !is_invisible(**c)));
                i = start + len + 1;
                if chars.get(i) == Some(&PDI) {
                    i += 1;
                }
                continue;
            }
        }
        if ZERO_WIDTH.contains(&c) {
            let before = out.chars().last().is_some_and(simple);
            let after = chars[i + 1..].iter().find(|c| !ZERO_WIDTH.contains(c)).is_some_and(|&c| simple(c) || c == LRI);
            if before && after {
                i += 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }

    // Map lookalikes back, word by word.
    let latin = out.chars().filter(char::is_ascii_alphabetic).count();
    let other = out.chars().filter(|&c| matches!(c, '\u{370}'..='\u{52F}') && c.is_alphabetic() && original_of(c).is_none()).count();
    let mostly_latin = latin >= other;
    let mut restored = String::with_capacity(out.len());
    let mut word = String::new();
    let flush = |word: &mut String, restored: &mut String| {
        let latin_only = word.chars().all(|c| c.is_ascii_alphanumeric() || original_of(c).is_some());
        if latin_only && (mostly_latin || word.contains(|c: char| c.is_ascii_alphabetic())) {
            restored.extend(word.chars().map(|c| original_of(c).unwrap_or(c)));
        } else {
            restored.push_str(word);
        }
        word.clear();
    };
    for c in out.chars() {
        if c.is_alphanumeric() {
            word.push(c);
        } else {
            flush(&mut word, &mut restored);
            restored.push(c);
        }
    }
    flush(&mut word, &mut restored);
    Some(restored)
}

/// Runs of letters and digits.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unscramble_restores_social_output() {
        let mut rng = Rng::from_seed([5; 32]);
        for _ in 0..50 {
            let r = obscure(SAMPLE, &SocialOptions::default(), &mut rng).unwrap();
            assert_eq!(unscramble(&r.text).as_deref(), Some(SAMPLE));
        }
        for options in [
            SocialOptions { lookalikes: true, joiners: false, reorder: false },
            SocialOptions { lookalikes: false, joiners: true, reorder: false },
            SocialOptions { lookalikes: false, joiners: false, reorder: true },
        ] {
            let r = obscure(SAMPLE, &options, &mut rng).unwrap();
            assert_eq!(unscramble(&r.text).as_deref(), Some(SAMPLE), "{options:?}");
        }
    }

    #[test]
    fn unscramble_leaves_ordinary_text_alone() {
        for text in [
            "Plain English, nothing to see.",
            "Мама мыла раму. Это просто текст.",
            "Η γλώσσα είναι ελληνική.",
            "Family: 👨\u{200D}👩\u{200D}👧 and a flag 🏳\u{FE0F}\u{200D}🌈",
            "Mixed scripts in separate words: hello мир",
        ] {
            assert_eq!(unscramble(text), None, "{text}");
        }
        // Once Social has been at it, real Cyrillic words and emoji joiners survive.
        let pasted = format!("{} мир 👨\u{200D}👩", "h\u{200C}ello wоrld");
        assert_eq!(unscramble(&pasted).as_deref(), Some("hello world мир 👨\u{200D}👩"));
    }

    #[test]
    fn unscramble_keeps_words_that_are_real_cyrillic() {
        // "а", "оса" and "сор" are spelt only with letters that look Latin.
        let text = "Большая оса и сор, а потом тишина.";
        let r = obscure(text, &SocialOptions::default(), &mut Rng::from_seed([4; 32])).unwrap();
        assert_eq!(unscramble(&r.text).as_deref(), Some(text));
    }

    const SAMPLE: &str = "Hello, world! This is a test of UnCapture (v1) [ok] {x} <y>.\nSecond line: 1234 - done?";

    #[test]
    fn round_trips_through_reveal() {
        let mut rng = Rng::from_seed([7; 32]);
        for _ in 0..50 {
            let result = obscure(SAMPLE, &SocialOptions::default(), &mut rng).unwrap();
            assert_eq!(reveal(&result.text), SAMPLE);
            assert_ne!(result.text, SAMPLE);
        }
    }

    #[test]
    fn scraped_view_differs_from_input() {
        let mut rng = Rng::from_seed([1; 32]);
        let result = obscure("The quick brown fox jumps over the lazy dog", &SocialOptions::default(), &mut rng).unwrap();
        assert_ne!(result.scraped, "The quick brown fox jumps over the lazy dog");
        assert!(result.scrambled > 0 && result.scrambled <= result.characters);
    }

    #[test]
    fn layers_can_be_disabled() {
        let mut rng = Rng::from_seed([3; 32]);
        let none = SocialOptions { lookalikes: false, joiners: false, reorder: false };
        assert_eq!(obscure("plain text", &none, &mut rng).unwrap().text, "plain text");

        let only_joiners = SocialOptions { lookalikes: false, joiners: true, reorder: false };
        let r = obscure("abc", &only_joiners, &mut rng).unwrap();
        assert_eq!(r.scraped, "abc");
        assert!(r.text.chars().count() > 3);
    }

    #[test]
    fn brackets_are_never_reversed() {
        let mut rng = Rng::from_seed([9; 32]);
        let opts = SocialOptions { lookalikes: false, joiners: false, reorder: true };
        for _ in 0..30 {
            let r = obscure("(ab)[cd]{ef}<gh>", &opts, &mut rng).unwrap();
            for after_open in r.text.split(LRI).skip(1) {
                let inside = after_open.split(PDF).next().unwrap();
                assert!(!inside.contains(['(', ')', '[', ']', '{', '}', '<', '>']), "{inside:?}");
            }
            assert_eq!(reveal(&r.text), "(ab)[cd]{ef}<gh>");
        }
    }

    #[test]
    fn leaves_emoji_and_other_scripts_alone() {
        let mut rng = Rng::from_seed([5; 32]);
        let text = "hi 👋🏽 مرحبا 你好";
        let r = obscure(text, &SocialOptions::default(), &mut rng).unwrap();
        assert!(r.text.contains("👋🏽"));
        assert!(r.text.contains("مرحبا"));
        assert!(r.text.contains("你好"));
        assert_eq!(reveal(&r.text), text);
    }

    #[test]
    fn rejects_empty_input() {
        let mut rng = Rng::secure();
        assert!(obscure("   ", &SocialOptions::default(), &mut rng).is_err());
    }
}
