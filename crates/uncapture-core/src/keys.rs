//! Font keys: a 24-character code (120 bits) that deterministically rebuilds
//! the same cipher font, so many texts can share one hosted font file.
//!
//! Anyone holding a key can rebuild the font and decode every text made with
//! it, so keys are treated like passwords.

use sha2::{Digest, Sha256};

use crate::{font::Style, Rng};

/// Crockford-style base32: no I, L, O or U, so keys survive retyping.
pub const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const KEY_CHARS: usize = 24;

pub fn generate(rng: &mut Rng) -> String {
    let raw: String = (0..KEY_CHARS).map(|_| ALPHABET[rng.index(32)] as char).collect();
    group(&raw)
}

fn group(raw: &str) -> String {
    raw.as_bytes()
        .chunks(4)
        .map(|c| std::str::from_utf8(c).expect("ASCII"))
        .collect::<Vec<_>>()
        .join("-")
}

/// Normalise a typed or pasted key. Accepts any case, spaces or dashes, and
/// the usual misreadings (O for 0, I or L for 1).
pub fn parse(input: &str) -> Option<String> {
    let raw: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        })
        .collect();
    (raw.len() == KEY_CHARS && raw.bytes().all(|b| ALPHABET.contains(&b))).then(|| group(&raw))
}

pub fn is_valid(code: &str) -> bool {
    parse(code).as_deref() == Some(code)
}

/// The CSS family name for a key. One-way, so publishing the family name
/// does not reveal the key.
pub fn family_for(code: &str, style: Style) -> String {
    // v2: Shards fonts get new names, so a site never pairs a v0.1 font file with new text.
    let digest = Sha256::digest(format!("uncapture-family-v2:{code}").as_bytes());
    let hex: String = digest[..8].iter().map(|b| format!("{b:02X}")).collect();
    format!("UnCapture{hex}{}", style.suffix())
}

/// A fresh, unguessable family name for a one-off font.
pub fn random_family(rng: &mut Rng) -> String {
    let mut bytes = [0u8; 8];
    rng.fill(&mut bytes);
    let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
    format!("UnCapture{hex}")
}

/// `ABCD-••••-…-WXYZ` for display.
pub fn mask(code: &str) -> String {
    if code.len() < 8 {
        return "••••".into();
    }
    format!("{}-••••-••••-••••-••••-{}", &code[..4], &code[code.len() - 4..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_keys_parse() {
        let mut rng = Rng::secure();
        for _ in 0..20 {
            let key = generate(&mut rng);
            assert_eq!(key.len(), 29);
            assert!(is_valid(&key));
        }
    }

    #[test]
    fn parse_is_forgiving() {
        let key = "0123-4567-89AB-CDEF-GHJK-MNPQ";
        assert_eq!(parse("0123 4567 89ab cdef ghjk mnpq").as_deref(), Some(key));
        assert_eq!(parse("O123-4567-89AB-CDEF-GHJK-MNPQ").as_deref(), Some(key));
        assert_eq!(parse("0123-4567-89AB-CDEF-GHJK-MNP"), None);
        assert_eq!(parse("0123-4567-89AB-CDEF-GHJK-MNPU"), None);
    }

    #[test]
    fn family_names_are_stable_and_distinct() {
        let a = family_for("0123-4567-89AB-CDEF-GHJK-MNPQ", Style::Regular);
        assert_eq!(a, family_for("0123-4567-89AB-CDEF-GHJK-MNPQ", Style::Regular));
        assert_ne!(a, family_for("0123-4567-89AB-CDEF-GHJK-MNPR", Style::Regular));
        assert!(family_for("0123-4567-89AB-CDEF-GHJK-MNPQ", Style::Bold).ends_with("Bold"));
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric()));
    }
}
