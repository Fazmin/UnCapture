//! TrueType to WOFF 1.0: the same font with every table zlib-compressed.
//! Supported by every current browser; typically 40-55% smaller than the TTF.

use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::Compression;

pub fn from_ttf(ttf: &[u8]) -> Vec<u8> {
    let u16_at = |at: usize| u16::from_be_bytes([ttf[at], ttf[at + 1]]);
    let u32_at = |at: usize| u32::from_be_bytes([ttf[at], ttf[at + 1], ttf[at + 2], ttf[at + 3]]);
    let count = usize::from(u16_at(4));
    struct Table {
        tag: u32,
        checksum: u32,
        orig: u32,
        data: Vec<u8>,
    }
    let tables: Vec<Table> = (0..count)
        .map(|i| {
            let entry = 12 + i * 16;
            let (offset, length) = (u32_at(entry + 8) as usize, u32_at(entry + 12) as usize);
            let raw = &ttf[offset..offset + length];
            let mut z = ZlibEncoder::new(Vec::with_capacity(length), Compression::best());
            let packed = z.write_all(raw).and_then(|()| z.finish()).unwrap_or_default();
            Table {
                tag: u32_at(entry),
                checksum: u32_at(entry + 4),
                orig: length as u32,
                data: if !packed.is_empty() && packed.len() < length { packed } else { raw.to_vec() },
            }
        })
        .collect();
    let sfnt_size = 12 + 16 * count as u32 + tables.iter().map(|t| (t.orig + 3) & !3).sum::<u32>();
    let mut out = Vec::new();
    out.extend_from_slice(b"wOFF");
    out.extend_from_slice(&u32_at(0).to_be_bytes());
    out.extend_from_slice(&[0; 4]); // length, patched below
    out.extend_from_slice(&(count as u16).to_be_bytes());
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(&sfnt_size.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&[0; 20]); // metadata and private blocks: none
    let mut offset = 44 + 20 * count as u32;
    for t in &tables {
        for v in [t.tag, offset, t.data.len() as u32, t.orig, t.checksum] {
            out.extend_from_slice(&v.to_be_bytes());
        }
        offset += (t.data.len() as u32 + 3) & !3;
    }
    for t in &tables {
        out.extend_from_slice(&t.data);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    let length = out.len() as u32;
    out[8..12].copy_from_slice(&length.to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;
    use crate::font::{build_cipher, CipherRequest, FontSet, Style};
    use crate::Rng;

    /// Decode our own WOFF back to tables and compare with the TTF's.
    #[test]
    fn woff_round_trips_and_is_smaller() {
        let set = FontSet::bundled().unwrap();
        let font = build_cipher(
            CipherRequest { template: set.get(Style::Regular), chars: "The quick brown fox".chars().collect(), family: "UnCaptureW".into(), style: Style::Regular, reserved: Default::default() },
            &mut Rng::from_seed([3; 32]),
        )
        .unwrap();
        let ttf = &font.bytes;
        let woff = from_ttf(ttf);
        assert_eq!(&woff[..4], b"wOFF");
        assert_eq!(u32::from_be_bytes(woff[8..12].try_into().unwrap()) as usize, woff.len());
        assert!(woff.len() < ttf.len());
        let count = usize::from(u16::from_be_bytes([woff[12], woff[13]]));
        for i in 0..count {
            let e = 44 + i * 20;
            let word = |at: usize| u32::from_be_bytes(woff[e + at..e + at + 4].try_into().unwrap()) as usize;
            let (tag, offset, comp, orig) = (&woff[e..e + 4], word(4), word(8), word(12));
            let data = &woff[offset..offset + comp];
            let table = if comp < orig {
                let mut out = Vec::new();
                flate2::read::ZlibDecoder::new(data).read_to_end(&mut out).unwrap();
                out
            } else {
                data.to_vec()
            };
            let face_tag = ttf_parser::Tag::from_bytes(tag.try_into().unwrap());
            let raw = ttf_parser::RawFace::parse(ttf, 0).unwrap().table(face_tag).unwrap();
            assert_eq!(table, raw, "table {}", String::from_utf8_lossy(tag));
        }
    }
}
