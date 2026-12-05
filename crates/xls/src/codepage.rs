//! The code page of BIFF5/BIFF7 byte strings. (BIFF8 strings are Unicode.)

use crate::charmap;

/// The decoder of one CODEPAGE value.
#[derive(Clone, Copy)]
pub(crate) enum Decoder {
    /// A single-byte code page: the character of each byte.
    Single(&'static [u16; 256]),
    /// A multi-byte (CJK) code page.
    Multi(Cjk),
}

/// The multi-byte code pages. Each decodes as its decoder in Go
/// `golang.org/x/text` does: the same tables as WHATWG (looked up through
/// `encoding_rs`), and the x/text rules for a bad sequence, which consume
/// other bytes than WHATWG.
#[derive(Clone, Copy)]
pub(crate) enum Cjk {
    ShiftJis,
    Gbk,
    EucKr,
    Big5,
}

/// The GBK pairs that GB18030-2022 (and so WHATWG) moved from private use
/// to standard characters. x/text has no character for them.
const GBK_2022: [[u8; 2]; 19] = [
    [0xA6, 0xD9],
    [0xA6, 0xDA],
    [0xA6, 0xDB],
    [0xA6, 0xDC],
    [0xA6, 0xDD],
    [0xA6, 0xDE],
    [0xA6, 0xDF],
    [0xA6, 0xEC],
    [0xA6, 0xED],
    [0xA6, 0xF3],
    [0xA8, 0xBC],
    [0xFE, 0x59],
    [0xFE, 0x61],
    [0xFE, 0x66],
    [0xFE, 0x67],
    [0xFE, 0x6D],
    [0xFE, 0x7E],
    [0xFE, 0x90],
    [0xFE, 0xA0],
];

/// One step of a multi-byte decoder.
enum Step {
    /// A character of one byte.
    Char(char),
    /// A pair to look up; when the table has no character, U+FFFD that
    /// consumes `fail` bytes.
    Pair { fail: usize },
    /// U+FFFD that consumes this many bytes.
    Bad(usize),
}

impl Cjk {
    fn encoding(self) -> &'static encoding_rs::Encoding {
        match self {
            Cjk::ShiftJis => encoding_rs::SHIFT_JIS,
            Cjk::Gbk => encoding_rs::GBK,
            Cjk::EucKr => encoding_rs::EUC_KR,
            Cjk::Big5 => encoding_rs::BIG5,
        }
    }

    /// The step at lead byte `c0`, with the next byte `c1` if there is one.
    fn step(self, c0: u8, c1: Option<u8>) -> Step {
        if c0 < 0x80 {
            return Step::Char(char::from(c0));
        }
        let ascii_one = |c1: u8| if c1 < 0x80 { 1 } else { 2 };
        match self {
            Cjk::ShiftJis => match (c0, c1) {
                (0x80, _) => Step::Char('\u{80}'),
                (0xA1..=0xDF, _) => Step::Char(
                    char::from_u32(u32::from(c0) + (0xFF61 - 0xA1)).expect("half-width katakana"),
                ),
                (0x81..=0x9F | 0xE0..=0xFC, Some(c1)) => match c1 {
                    0x00..=0x3F | 0x7F => Step::Bad(1),
                    0xFD..=0xFF => Step::Bad(2),
                    _ => Step::Pair { fail: 2 },
                },
                _ => Step::Bad(1),
            },
            Cjk::Gbk => match (c0, c1) {
                (0x80, _) => Step::Char('€'),
                (0x81..=0xFE, Some(0x40..=0x7E | 0x80..=0xFE)) => Step::Pair { fail: 2 },
                _ => Step::Bad(1),
            },
            Cjk::Big5 => match (c0, c1) {
                (0x81..=0xFE, Some(c1)) => match c1 {
                    0x40..=0x7E | 0xA1..=0xFE => Step::Pair { fail: 2 },
                    0x00..=0x3F => Step::Bad(1),
                    _ => Step::Bad(2),
                },
                _ => Step::Bad(1),
            },
            Cjk::EucKr => match (c0, c1) {
                (0x81..=0xC6, Some(c1 @ (0x41..=0x5A | 0x61..=0x7A | 0x81..=0xFE)))
                | (0xC7..=0xFE, Some(c1 @ 0xA1..=0xFE)) => Step::Pair {
                    fail: ascii_one(c1),
                },
                (0x81..=0xFE, Some(c1)) => Step::Bad(ascii_one(c1)),
                _ => Step::Bad(1),
            },
        }
    }

    /// The text of a valid pair, or `None` where the x/text table has no
    /// character: WHATWG gives private use characters to some pointers,
    /// x/text gives none.
    fn pair(self, pair: [u8; 2]) -> Option<String> {
        let s = self
            .encoding()
            .decode_without_bom_handling_and_without_replacement(&pair)?;
        let private = s.chars().any(|c| ('\u{E000}'..='\u{F8FF}').contains(&c));
        let gb2022 = matches!(self, Cjk::Gbk) && GBK_2022.contains(&pair);
        (!private && !gb2022).then(|| s.into_owned())
    }

    fn decode(self, b: &[u8]) -> String {
        let mut out = String::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            let c1 = b.get(i + 1).copied();
            i += match self.step(b[i], c1) {
                Step::Char(c) => {
                    out.push(c);
                    1
                }
                Step::Pair { fail } => match self.pair([b[i], c1.expect("pair")]) {
                    Some(s) => {
                        out.push_str(&s);
                        2
                    }
                    None => {
                        out.push('\u{FFFD}');
                        fail
                    }
                },
                Step::Bad(n) => {
                    out.push('\u{FFFD}');
                    n
                }
            };
        }
        out
    }
}

impl Decoder {
    /// The decoder of a CODEPAGE value. An unknown code page decodes as
    /// Windows-1252, the code page Excel writes by default.
    pub(crate) fn for_code_page(cp: u16) -> Decoder {
        use Decoder::{Multi, Single};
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
            866 => Single(&charmap::CP866),
            874 => Single(&charmap::WINDOWS_874),
            932 => Multi(Cjk::ShiftJis),
            936 => Multi(Cjk::Gbk),
            949 => Multi(Cjk::EucKr),
            950 => Multi(Cjk::Big5),
            1250 => Single(&charmap::WINDOWS_1250),
            1251 => Single(&charmap::WINDOWS_1251),
            1253 => Single(&charmap::WINDOWS_1253),
            1254 => Single(&charmap::WINDOWS_1254),
            1255 => Single(&charmap::WINDOWS_1255),
            1256 => Single(&charmap::WINDOWS_1256),
            1257 => Single(&charmap::WINDOWS_1257),
            1258 => Single(&charmap::WINDOWS_1258),
            10000 | 32768 => Single(&charmap::MACINTOSH),
            10007 => Single(&charmap::MACINTOSH_CYRILLIC),
            // 1252, 367 (ASCII), 32769, and unknown code pages.
            _ => Single(&charmap::WINDOWS_1252),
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
            Decoder::Multi(cjk) => cjk.decode(b),
        }
    }
}

/// The CODEPAGE decoder, for the differential test.
#[doc(hidden)]
pub fn decode_code_page(cp: u16, b: &[u8]) -> String {
    Decoder::for_code_page(cp).decode(b)
}
