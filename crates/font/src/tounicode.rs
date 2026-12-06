//! `/ToUnicode` CMaps: `bfchar` and `bfrange` sections, for text extraction.
//! Port of Go `tounicode.go`.

use std::collections::HashMap;

use omnidoc_pdf::{ContentItem, ContentScanner, Dict, Document, Object};

/// The code to character map of a font dictionary; `None` if there is no
/// usable `/ToUnicode` stream.
pub(crate) fn parse_to_unicode(doc: &Document, font_dict: &Dict) -> Option<HashMap<u32, u32>> {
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

pub(crate) fn parse_to_unicode_cmap(data: &[u8]) -> Option<HashMap<u32, u32>> {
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

fn add_bf_char(out: &mut HashMap<u32, u32>, ops: &[Object]) {
    let (Object::String(src), Object::String(dst)) = (&ops[0], &ops[1]) else {
        return;
    };
    let Some(code) = code_int(src) else { return };
    let r = first_rune_utf16_be(dst);
    if r != 0 {
        out.insert(code, r);
    }
}

fn add_bf_range(out: &mut HashMap<u32, u32>, ops: &[Object]) {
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
        // U+FFFF in that unit are not mapped (Go wraps them to U+0000 and
        // up).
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
                let r = first_rune(&u);
                if r != 0 {
                    out.insert(c, r);
                }
            }
        }
        Object::Array(dst) => {
            for (c, o) in (lo..=hi).zip(dst.iter()) {
                let Object::String(s) = o else { continue };
                let r = first_rune_utf16_be(s);
                if r != 0 {
                    out.insert(c, r);
                }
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

fn utf16_units(b: &[u8]) -> Vec<u16> {
    b.chunks_exact(2)
        .map(|p| u16::from_be_bytes([p[0], p[1]]))
        .collect()
}

/// The first character; a surrogate with no pair is U+FFFD. 0 if empty.
fn first_rune(units: &[u16]) -> u32 {
    char::decode_utf16(units.iter().copied())
        .next()
        .map_or(0, |r| u32::from(r.unwrap_or(char::REPLACEMENT_CHARACTER)))
}

fn first_rune_utf16_be(b: &[u8]) -> u32 {
    first_rune(&utf16_units(b))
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
        assert_eq!(m[&0x01], 0x41);
        assert_eq!((m[&0x10], m[&0x11], m[&0x12]), (0x61, 0x62, 0x63));
        assert_eq!((m[&0x20], m[&0x21]), (0x58, 0x1F600));
        assert_eq!(m[&0x30], 0xFFFD, "a lone surrogate");
        assert_eq!(m.len(), 7);
        assert!(parse_to_unicode_cmap(b"begincmap endcmap").is_none());
    }

    // Rule `no-go-int-wrap-pdf`: a range does not count past U+FFFF in
    // its last unit.
    #[test]
    fn bfrange_does_not_wrap() {
        let m = parse_to_unicode_cmap(b"1 beginbfrange <01> <04> <FFFE> endbfrange").unwrap();
        assert_eq!((m[&0x01], m[&0x02]), (0xFFFE, 0xFFFF));
        assert_eq!(m.len(), 2, "{m:?}");
    }
}
