//! `/ToUnicode` CMaps: `bfchar` and `bfrange` sections, for text extraction.

use std::collections::HashMap;

use omnidoc_pdf::{ContentItem, ContentScanner, Dict, Document, Object};

/// The characters of each code. A code can be more than one character: a
/// ligature (`fi`), or an emoji sequence that the font draws as one glyph.
pub(crate) type UnicodeMap = HashMap<u32, Box<[u32]>>;

/// The most UTF-16 units of one destination string: 512 bytes (ISO
/// 32000-1 9.10.3, "dstString"). The units after them are not read.
const MAX_UNITS: usize = 256;

/// The code to character map of a font dictionary; `None` if there is no
/// usable `/ToUnicode` stream.
pub(crate) fn parse_to_unicode(doc: &Document, font_dict: &Dict) -> Option<UnicodeMap> {
    let stream = doc.get_stream(font_dict.get("ToUnicode"))?;
    let (data, _) = doc.decoded_stream(&stream).ok()?;
    parse_to_unicode_cmap(&data)
}

#[derive(PartialEq)]
enum Mode {
    None,
    BfChar,
    BfRange,
}

pub(crate) fn parse_to_unicode_cmap(data: &[u8]) -> Option<UnicodeMap> {
    let mut out = HashMap::new();
    let mut scanner = ContentScanner::new(data);
    let mut mode = Mode::None;
    let mut operands: Vec<Object> = Vec::new();
    // A scan error ends the map with the entries so far.
    while let Ok(Some(item)) = scanner.next_item() {
        match item {
            ContentItem::Operand(obj) => {
                operands.push(obj);
                if mode == Mode::BfChar && operands.len() == 2 {
                    add_bf_char(&mut out, &operands);
                    operands.clear();
                } else if mode == Mode::BfRange && operands.len() == 3 {
                    add_bf_range(&mut out, &operands);
                    operands.clear();
                }
            }
            ContentItem::Operator(op) => {
                mode = match op.as_str() {
                    "beginbfchar" => Mode::BfChar,
                    "beginbfrange" => Mode::BfRange,
                    _ => Mode::None,
                };
                operands.clear();
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

fn add_bf_char(out: &mut UnicodeMap, ops: &[Object]) {
    let (Object::String(src), Object::String(dst)) = (&ops[0], &ops[1]) else {
        return;
    };
    let Some(code) = code_int(src) else { return };
    insert(out, code, &utf16_units(dst));
}

/// Maps `code` to the characters of `units`; a map to no character is not
/// kept.
fn insert(out: &mut UnicodeMap, code: u32, units: &[u16]) {
    let runes = runes(units);
    if !runes.is_empty() {
        out.insert(code, runes);
    }
}

fn add_bf_range(out: &mut UnicodeMap, ops: &[Object]) {
    let (Object::String(lo), Object::String(hi)) = (&ops[0], &ops[1]) else {
        return;
    };
    let (Some(lo), Some(hi)) = (code_int(lo), code_int(hi)) else {
        return;
    };
    if hi < lo || hi - lo > 0xFFFF {
        return;
    }
    match &ops[2] {
        // The last UTF-16 unit counts up through the range. The codes past
        // U+FFFF in that unit are not mapped.
        Object::String(dst) => {
            let units = utf16_units(dst);
            let Some((&last, head)) = units.split_last() else {
                return;
            };
            for c in lo..=hi {
                let Some(unit) = u16::try_from(c - lo).ok().and_then(|k| last.checked_add(k))
                else {
                    break;
                };
                let mut u = head.to_vec();
                u.push(unit);
                insert(out, c, &u);
            }
        }
        Object::Array(dst) => {
            for (c, o) in (lo..=hi).zip(dst.iter()) {
                let Object::String(s) = o else { continue };
                insert(out, c, &utf16_units(s));
            }
        }
        _ => {}
    }
}

/// A code of 1 to 4 bytes, big-endian.
fn code_int(b: &[u8]) -> Option<u32> {
    if b.is_empty() || b.len() > 4 {
        return None;
    }
    Some(b.iter().fold(0u32, |v, &c| v << 8 | u32::from(c)))
}

/// The UTF-16 units of a string, up to [`MAX_UNITS`].
fn utf16_units(b: &[u8]) -> Vec<u16> {
    b.chunks_exact(2)
        .take(MAX_UNITS)
        .map(|p| u16::from_be_bytes([p[0], p[1]]))
        .collect()
}

/// The characters; a surrogate with no pair is U+FFFD, and U+0000 is not
/// a character of the text.
fn runes(units: &[u16]) -> Box<[u32]> {
    char::decode_utf16(units.iter().take(MAX_UNITS).copied())
        .map(|r| u32::from(r.unwrap_or(char::REPLACEMENT_CHARACTER)))
        .filter(|&r| r != 0)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bfchar_and_bfrange() {
        let cmap = b"1 beginbfchar <01> <0041> endbfchar\n\
            2 beginbfrange <10> <12> <0061> <20> <21> [<0058> <D83DDE00>] endbfrange\n\
            1 beginbfchar <30> <D800> endbfchar";
        let m = parse_to_unicode_cmap(cmap).unwrap();
        let one = |c: u32| -> u32 {
            assert_eq!(m[&c].len(), 1, "{:?}", m[&c]);
            m[&c][0]
        };
        assert_eq!(one(0x01), 0x41);
        assert_eq!((one(0x10), one(0x11), one(0x12)), (0x61, 0x62, 0x63));
        assert_eq!((one(0x20), one(0x21)), (0x58, 0x1F600));
        assert_eq!(one(0x30), 0xFFFD, "a lone surrogate");
        assert_eq!(m.len(), 7);
        assert!(parse_to_unicode_cmap(b"begincmap endcmap").is_none());
    }

    // A code maps to each character of its destination: a ligature, an
    // emoji sequence; a range counts up the last unit of a sequence.
    #[test]
    fn more_than_one_character() {
        let cmap = b"2 beginbfchar <01> <00660069> <02> <D83CDDEFD83CDDF5> endbfchar\n\
            1 beginbfrange <03> <04> <00660066> endbfrange";
        let m = parse_to_unicode_cmap(cmap).unwrap();
        assert_eq!(&*m[&0x01], [0x66, 0x69]);
        assert_eq!(&*m[&0x02], [0x1F1EF, 0x1F1F5]);
        assert_eq!(
            (&*m[&0x03], &*m[&0x04]),
            (&[0x66, 0x66][..], &[0x66, 0x67][..])
        );
        // A destination is read up to 256 units.
        let long = format!("1 beginbfchar <05> <{}> endbfchar", "0041".repeat(300));
        assert_eq!(
            parse_to_unicode_cmap(long.as_bytes()).unwrap()[&0x05].len(),
            256
        );
    }

    // Rule `no-go-int-wrap-pdf`: a range does not count past U+FFFF in
    // its last unit.
    #[test]
    fn bfrange_does_not_wrap() {
        let m = parse_to_unicode_cmap(b"1 beginbfrange <01> <04> <FFFE> endbfrange").unwrap();
        assert_eq!((&*m[&0x01], &*m[&0x02]), (&[0xFFFE][..], &[0xFFFF][..]));
        assert_eq!(m.len(), 2, "{m:?}");
    }
}
