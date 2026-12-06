//! The code page of BIFF5/BIFF7 byte strings. (BIFF8 strings are Unicode.)

use encoding_rs::Encoding;

use crate::charmap;

/// The decoder of one CODEPAGE value.
#[derive(Clone, Copy)]
pub(crate) enum Decoder {
    /// A DOS code page that `encoding_rs` does not have: the character of
    /// each byte.
    Single(&'static [u16; 256]),
    /// A code page of the WHATWG Encoding Standard, through `encoding_rs`.
    Encoding(&'static Encoding),
}

impl Decoder {
    /// The decoder of a CODEPAGE value. An unknown code page decodes as
    /// Windows-1252, the code page Excel writes by default.
    pub(crate) fn for_code_page(cp: u16) -> Decoder {
        use Decoder::Single;
        let e = |enc| Decoder::Encoding(enc);
        match cp {
            437 => Single(&charmap::CP437),
            850 => Single(&charmap::CP850),
            852 => Single(&charmap::CP852),
            855 => Single(&charmap::CP855),
            858 => Single(&charmap::CP858),
            860 => Single(&charmap::CP860),
            862 => Single(&charmap::CP862),
            863 => Single(&charmap::CP863),
            865 => Single(&charmap::CP865),
            866 => e(encoding_rs::IBM866),
            874 => e(encoding_rs::WINDOWS_874),
            932 => e(encoding_rs::SHIFT_JIS),
            936 => e(encoding_rs::GBK),
            949 => e(encoding_rs::EUC_KR),
            950 => e(encoding_rs::BIG5),
            1250 => e(encoding_rs::WINDOWS_1250),
            1251 => e(encoding_rs::WINDOWS_1251),
            1253 => e(encoding_rs::WINDOWS_1253),
            1254 => e(encoding_rs::WINDOWS_1254),
            1255 => e(encoding_rs::WINDOWS_1255),
            1256 => e(encoding_rs::WINDOWS_1256),
            1257 => e(encoding_rs::WINDOWS_1257),
            1258 => e(encoding_rs::WINDOWS_1258),
            10000 | 32768 => e(encoding_rs::MACINTOSH),
            10007 => e(encoding_rs::X_MAC_CYRILLIC),
            // 1252, 367 (ASCII), 32769, and unknown code pages.
            _ => e(encoding_rs::WINDOWS_1252),
        }
    }

    /// Decodes a byte string. A byte the code page cannot map becomes
    /// U+FFFD.
    pub(crate) fn decode(self, b: &[u8]) -> String {
        match self {
            Decoder::Single(table) => b
                .iter()
                .map(|&c| char::from_u32(u32::from(table[usize::from(c)])).unwrap_or('\u{FFFD}'))
                .collect(),
            Decoder::Encoding(enc) => enc.decode_without_bom_handling(b).0.into_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Decoder;

    fn decode(cp: u16, b: &[u8]) -> String {
        Decoder::for_code_page(cp).decode(b)
    }

    // The code pages that encoding_rs has decode as it decodes them (the
    // WHATWG Encoding Standard), with no x/text rule on top.
    #[test]
    fn encoding_rs_code_pages() {
        // A byte with no character in Windows-1252 is the C1 control.
        assert_eq!(decode(1252, b"a\x81b"), "a\u{81}b");
        assert_eq!(decode(0, b"\x81"), "\u{81}");
        assert_eq!(decode(1251, b"\xC0"), "А");
        assert_eq!(decode(866, b"\x80"), "А");
        assert_eq!(decode(10000, b"\x80"), "Ä");
        // GBK: a pair that GB18030-2022 moved, and a private use pair.
        assert_eq!(decode(936, b"\xA6\xD9"), "\u{FE10}");
        assert_eq!(decode(936, b"\xAA\xA1"), "\u{E000}");
        assert_eq!(decode(932, b"\x82\xA0"), "あ");
        assert_eq!(decode(950, b"\xA4\x40"), "一");
        // A bad trail byte that is ASCII is read again as ASCII.
        assert_eq!(decode(949, b"\xC7\x41"), "\u{FFFD}A");
        assert_eq!(decode(932, b"\x81"), "\u{FFFD}");
    }

    // encoding_rs has no DOS code pages other than 866: these keep their
    // tables.
    #[test]
    fn dos_code_pages() {
        assert_eq!(decode(437, b"\x80\xFF"), "Ç\u{A0}");
        assert_eq!(decode(850, b"\xD5"), "ı");
    }
}
