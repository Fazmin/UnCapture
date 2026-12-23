//! The plain text button (experimental, [`crate::web::WebOptions::reader`]): a way
//! into protected text for people the drawn letters don't work for, such as anyone
//! using a screen reader, a translator or their own reading font.
//!
//! The embed carries the text encrypted, and a visible button opens it. The key
//! isn't in the page: it comes from one of [`GUESSES`] secrets, and the page has to
//! try them one after another, each costing [`ITERATIONS`] rounds of PBKDF2. Making
//! an embed costs one try. Opening it costs half of them on average: around a second
//! of computing, for a reader and a scraper alike (tests/reader-check.mjs measures it).
//!
//! This is a small price, not a lock. A scraper that presses the button, or that is
//! written to do the same arithmetic, gets the exact text. One that only
//! downloads pages, or decodes fonts, still gets nothing.

use aes::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use sha2::{Digest, Sha256};

use crate::web::escape_html;
use crate::Rng;

/// The button's default wording.
pub const DEFAULT_LABEL: &str = "Read as plain text";

/// Secrets the page has to search. One byte, so the script can count to it.
const GUESSES: u32 = 256;
/// PBKDF2 rounds per guess: enough that the cost is hashing, not calling the browser's crypto.
const ITERATIONS: u32 = 40_000;

/// The button's HTML, and the id of the block it stands in for.
#[derive(Clone, Debug)]
pub struct Sealed {
    pub id: String,
    pub button: String,
}

/// PBKDF2-HMAC-SHA-256 for a 32-byte key (a single output block).
fn pbkdf2(secret: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    debug_assert!(secret.len() <= 64);
    let pad = |byte: u8| {
        let mut block = [byte; 64];
        block.iter_mut().zip(secret).for_each(|(b, s)| *b ^= s);
        Sha256::new().chain_update(block)
    };
    let (inner, outer) = (pad(0x36), pad(0x5C));
    let hmac = |parts: &[&[u8]]| -> [u8; 32] {
        let mut hash = inner.clone();
        parts.iter().for_each(|p| hash.update(p));
        outer.clone().chain_update(hash.finalize()).finalize().into()
    };
    let mut u = hmac(&[salt, &1u32.to_be_bytes()]);
    let mut out = u;
    for _ in 1..iterations {
        u = hmac(&[&u]);
        out.iter_mut().zip(u).for_each(|(o, b)| *o ^= b);
    }
    out
}

/// Encrypt `text` and write the button that opens it.
///
/// The derived 32 bytes are an AES-128 key, then a check value that tells the page
/// when it has the right guess. The salt is fresh for every embed, so it doubles as the IV.
pub fn seal(text: &str, label: &str, rng: &mut Rng) -> Sealed {
    seal_with(text, label, ITERATIONS, rng)
}

fn seal_with(text: &str, label: &str, iterations: u32, rng: &mut Rng) -> Sealed {
    let mut salt = [0u8; 16];
    rng.fill(&mut salt);
    let secret = rng.below(GUESSES) as u8;
    let derived = pbkdf2(&[secret], &salt, iterations);
    let mut key = [0u8; 16];
    key.copy_from_slice(&derived[..16]);
    let sealed = cbc::Encryptor::<aes::Aes128>::new(&key.into(), &salt.into()).encrypt_padded_vec_mut::<Pkcs7>(text.as_bytes());

    let id = format!("uc-{}", salt[..8].iter().map(|b| format!("{b:02x}")).collect::<String>());
    let label = Some(label.trim()).filter(|l| !l.is_empty()).unwrap_or(DEFAULT_LABEL);
    // Hidden with an inline style until the script runs: themes often override the
    // `hidden` attribute, and a button that can't work shouldn't show.
    let button = format!(
        "<button type=\"button\" aria-controls=\"{id}\" data-uncapture=\"{iterations}.{}.{}.{}\" \
         style=\"display:none;font:inherit;font-size:.85em;color:inherit;background:none;border:1px solid currentColor;\
         border-radius:0;padding:.35em .75em;margin:0 0 1em;cursor:pointer\">{}</button>",
        BASE64.encode(salt),
        BASE64.encode(&derived[16..]),
        BASE64.encode(sealed),
        escape_html(label),
    );
    Sealed { id, button }
}

/// Wires up every button on the page once, so repeated embeds and moved scripts are fine.
/// Without script, or on a page not served over https (no WebCrypto), the embed is
/// exactly as it would be without a button. Kept free of `<` and `&`, which some
/// site editors rewrite inside scripts.
pub const SCRIPT: &str = concat!(
    "<script>(function(){var S=window.crypto?crypto.subtle:null;if(!S)return;",
    "function B(s){return Uint8Array.from(atob(s),function(c){return c.charCodeAt(0)})}",
    "document.querySelectorAll(\"button[data-uncapture]\").forEach(function(b){",
    "var t=document.getElementById(b.getAttribute(\"aria-controls\"));if(!t||b.__uc)return;b.__uc=1;",
    "var p=b.getAttribute(\"data-uncapture\").split(\".\"),n=+p[0],salt=B(p[1]),label=b.textContent,busy=0;",
    // Screen readers would spell out the private-use codes, so they get the button instead.
    "t.setAttribute(\"aria-hidden\",\"true\");b.style.display=\"\";",
    "function derive(g){return S.importKey(\"raw\",Uint8Array.of(g),\"PBKDF2\",false,[\"deriveBits\"]).then(function(k){",
    "return S.deriveBits({name:\"PBKDF2\",hash:\"SHA-256\",salt:salt,iterations:n},k,256)})}",
    "function find(g){if(g===256)throw 0;b.textContent=label+\" \"+Math.round(g/2.56)+\"%\";",
    "return derive(g).then(function(d){return btoa(String.fromCharCode.apply(null,new Uint8Array(d,16)))===p[2]?d:find(g+1)})}",
    "b.addEventListener(\"click\",function(){if(busy)return;busy=1;b.setAttribute(\"aria-busy\",\"true\");",
    "find(0).then(function(d){return S.importKey(\"raw\",new Uint8Array(d,0,16),\"AES-CBC\",false,[\"decrypt\"])})",
    ".then(function(k){return S.decrypt({name:\"AES-CBC\",iv:salt},k,B(p[3]))}).then(function(x){",
    "var d=document.createElement(\"div\");d.tabIndex=-1;d.style.outline=\"none\";",
    "new TextDecoder().decode(x).split(/\\n\\s*\\n/).forEach(function(s){var e=document.createElement(\"p\");",
    "e.dir=\"auto\";e.style.whiteSpace=\"pre-wrap\";e.textContent=s;d.appendChild(e)});",
    "t.parentNode.insertBefore(d,t);t.style.display=\"none\";b.remove();d.focus()})",
    ".catch(function(){busy=0;b.removeAttribute(\"aria-busy\");b.textContent=label})})})})()</script>"
);

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockDecryptMut;

    fn payload(button: &str) -> Vec<String> {
        let data = button.split("data-uncapture=\"").nth(1).unwrap().split('"').next().unwrap();
        data.split('.').map(str::to_string).collect()
    }

    #[test]
    fn pbkdf2_matches_the_published_vectors() {
        // RFC 7914, section 11 (first 32 bytes).
        let hex = |b: [u8; 32]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(hex(pbkdf2(b"passwd", b"salt", 1)), "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc");
        assert_eq!(hex(pbkdf2(b"Password", b"NaCl", 80_000)), "4ddcd8f60b98be21830cee5ef22701f9641a4418d04c0414aeff08876b34ab56");
    }

    #[test]
    fn the_search_opens_the_exact_text() {
        let text = "Привіт, reader.\n\nSecond paragraph — “quoted” 你好 👋";
        // A low price keeps the test quick; tests/reader-check.mjs opens a real one.
        let s = seal_with(text, "  ", 50, &mut Rng::from_seed([9; 32]));
        assert!(s.button.contains(DEFAULT_LABEL) && s.button.contains(&s.id));
        let p = payload(&s.button);
        let (iterations, salt) = (p[0].parse().unwrap(), BASE64.decode(&p[1]).unwrap());
        let hits: Vec<[u8; 32]> =
            (0..GUESSES).map(|g| pbkdf2(&[g as u8], &salt, iterations)).filter(|d| BASE64.encode(&d[16..]) == p[2]).take(1).collect();
        let iv: [u8; 16] = salt.try_into().unwrap();
        let key: [u8; 16] = hits[0][..16].try_into().unwrap();
        let plain = cbc::Decryptor::<aes::Aes128>::new(&key.into(), &iv.into())
            .decrypt_padded_vec_mut::<Pkcs7>(&BASE64.decode(&p[3]).unwrap())
            .unwrap();
        assert_eq!(String::from_utf8(plain).unwrap(), text);
    }

    #[test]
    fn every_embed_is_sealed_afresh_and_the_label_is_escaped() {
        let mut rng = Rng::secure();
        let (a, b) = (seal("same", "Lire <le> texte", &mut rng), seal("same", "x", &mut rng));
        assert_ne!(a.id, b.id);
        assert_ne!(payload(&a.button)[3], payload(&b.button)[3]);
        assert!(a.button.contains("Lire &lt;le&gt; texte</button>"));
    }

    #[test]
    fn the_script_survives_site_editors() {
        let body = SCRIPT.trim_start_matches("<script>").trim_end_matches("</script>");
        assert!(!body.contains(['<', '&', '\n']), "characters some editors rewrite");
    }
}
