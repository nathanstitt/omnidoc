//! Port of Go `pkg/internal/filter/filter_test.go`. Test names keep the Go
//! names.

use omnidoc_filter::{decode, decode_with_limit, is_image_filter, ErrorKind, Params, Stage};

fn stage(name: &str, params: Params) -> Stage {
    Stage {
        name: name.into(),
        params,
    }
}

/// zlib of "the quick brown fox jumps over the lazy dog" (default level).
const FOX_ZLIB: &[u8] = &[
    0x78, 0x9c, 0x2b, 0xc9, 0x48, 0x55, 0x28, 0x2c, 0xcd, 0x4c, 0xce, 0x56, 0x48, 0x2a, 0xca, 0x2f,
    0xcf, 0x53, 0x48, 0xcb, 0xaf, 0x50, 0xc8, 0x2a, 0xcd, 0x2d, 0x28, 0x56, 0xc8, 0x2f, 0x4b, 0x2d,
    0x52, 0x28, 0x01, 0x4a, 0xe7, 0x24, 0x56, 0x55, 0x2a, 0xa4, 0xe4, 0xa7, 0x03, 0x00, 0x61, 0x3c,
    0x0f, 0xfa,
];

/// zlib of the bytes `[0, 10, 2, 5]` as a stored block.
const ROWS_ZLIB: &[u8] = &[
    0x78, 0x01, 0x01, 0x04, 0x00, 0xfb, 0xff, 0x00, 0x0a, 0x02, 0x05, 0x00, 0x2b, 0x00, 0x12,
];

#[test]
fn flate_decode() {
    let got = decode(FOX_ZLIB, &[Stage::new("FlateDecode")]).unwrap();
    assert_eq!(&*got, b"the quick brown fox jumps over the lazy dog");
}

#[test]
fn ascii_hex_decode() {
    for (input, want) in [
        ("48656C6C6F>", "Hello"),
        ("48 65 6C 6C 6F>", "Hello"),
        ("4>", "@"),
    ] {
        let got = decode(input.as_bytes(), &[Stage::new("ASCIIHexDecode")]).unwrap();
        assert_eq!(&*got, want.as_bytes(), "{input}");
    }
}

#[test]
fn ascii85_decode() {
    assert_eq!(
        &*decode(b"9jqo^~>", &[Stage::new("ASCII85Decode")]).unwrap(),
        b"Man "
    );
}

#[test]
fn ascii85_zero_shortcut() {
    assert_eq!(
        &*decode(b"z~>", &[Stage::new("ASCII85Decode")]).unwrap(),
        &[0, 0, 0, 0]
    );
}

// --- Not in the Go file: rule `ascii85-overflow-error`. Go wraps a group
// above `s8W-!` to 32 bits. ---

#[test]
fn ascii85_largest_group() {
    assert_eq!(
        &*decode(b"s8W-!~>", &[Stage::new("ASCII85Decode")]).unwrap(),
        &[0xFF; 4]
    );
}

#[test]
fn ascii85_overflow_is_an_error() {
    // "s8W-\"" is 2^32; "uuuuu" is far above. A short last group is padded
    // with `u`, so "uu" overflows also.
    for input in [&b"s8W-\"~>"[..], b"uuuuu~>", b"uu~>"] {
        let err = decode(input, &[Stage::new("ASCII85Decode")]).unwrap_err();
        assert_eq!(
            err.kind(),
            ErrorKind::Malformed,
            "{}",
            String::from_utf8_lossy(input)
        );
    }
}

#[test]
fn run_length_decode() {
    let input = [2, b'A', b'B', b'C', 254, b'Z', 128];
    assert_eq!(
        &*decode(&input, &[Stage::new("RunLengthDecode")]).unwrap(),
        b"ABCZZZ"
    );
}

#[test]
fn filter_chain() {
    let params = Params {
        predictor: 12,
        columns: 1,
        colors: 1,
        bits_per_component: 8,
        ..Default::default()
    };
    let got = decode(ROWS_ZLIB, &[stage("FlateDecode", params)]).unwrap();
    assert_eq!(&*got, &[10, 15], "row 1 is Up of row 0");
}

#[test]
fn unsupported_image_filter() {
    let err = decode(b"data", &[Stage::new("DCTDecode")]).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Unsupported);
    assert!(is_image_filter("DCTDecode"));
}

struct BitWriter {
    out: Vec<u8>,
    cur: u8,
    n_bits: u32,
}

impl BitWriter {
    fn write(&mut self, val: u32, n: u32) {
        for i in (0..n).rev() {
            self.cur = (self.cur << 1) | ((val >> i) & 1) as u8;
            self.n_bits += 1;
            if self.n_bits == 8 {
                self.out.push(self.cur);
                (self.cur, self.n_bits) = (0, 0);
            }
        }
    }

    fn bytes(mut self) -> Vec<u8> {
        if self.n_bits > 0 {
            self.out.push(self.cur << (8 - self.n_bits));
        }
        self.out
    }
}

fn lzw_clear_a_b_eod() -> Vec<u8> {
    let mut bits = BitWriter {
        out: Vec::new(),
        cur: 0,
        n_bits: 0,
    };
    for code in [256, 65, 66, 257] {
        bits.write(code, 9);
    }
    bits.bytes()
}

#[test]
fn lzw_round_trip_known_vector() {
    assert_eq!(
        &*decode(&lzw_clear_a_b_eod(), &[Stage::new("LZWDecode")]).unwrap(),
        b"AB"
    );
}

#[test]
fn lzw_early_change_distinct() {
    for early_change in [None, Some(0), Some(1)] {
        let params = Params {
            early_change,
            ..Default::default()
        };
        let data = lzw_clear_a_b_eod();
        let got = decode(&data, &[stage("LZWDecode", params)]).unwrap();
        assert_eq!(&*got, b"AB", "{early_change:?}");
    }
}

// --- Not in the Go file: the contract of the error kinds and the limit. ---

#[test]
fn error_names_the_stage() {
    let err = decode(b"zz>", &[Stage::new("RL"), Stage::new("AHx")]).unwrap_err();
    assert_eq!((err.stage(), err.kind()), (1, ErrorKind::Malformed));
    assert!(err.to_string().starts_with("filter 1 (AHx): "), "{err}");
}

#[test]
fn limit_is_checked_after_each_stage() {
    let input = [129, 7].repeat(10); // 10 runs of 128 bytes
    assert_eq!(
        decode_with_limit(&input, &[Stage::new("RL")], 1280)
            .unwrap()
            .len(),
        1280
    );
    let err = decode_with_limit(&input, &[Stage::new("RL")], 1279).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::TooLarge);
}

#[test]
fn no_stages_gives_the_input_with_no_copy() {
    let raw = b"abc";
    assert!(
        matches!(decode(raw, &[]).unwrap(), std::borrow::Cow::Borrowed(b) if std::ptr::eq(b, raw))
    );
}
