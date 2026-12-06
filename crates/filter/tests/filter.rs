//! Tests of the stream filters, the predictors, the error kinds and the
//! size limit.

use omnidoc_filter::{
    decode, decode_with_limit, is_image_filter, ErrorKind, Params, Stage, StageError,
};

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

// --- Rule `zlib-ignore-checksum`: the Adler-32 is not checked, and data
// that fails to inflate is not decoded again as raw deflate. ---

#[test]
fn zlib_bad_checksum_is_ignored() {
    let mut data = FOX_ZLIB.to_vec();
    let n = data.len();
    data[n - 1] ^= 0xFF;
    let got = decode(&data, &[Stage::new("FlateDecode")]).unwrap();
    assert_eq!(&*got, b"the quick brown fox jumps over the lazy dog");
}

#[test]
fn zlib_corrupt_data_is_not_read_again_as_raw_deflate() {
    // After the zlib header 78 01, the stored block length FFFE has a bad
    // complement, so the zlib data is corrupt. Read from the first byte as
    // raw deflate, the same bytes are a stored block of "A" and an empty
    // last block.
    let data = [
        0x78, 0x01, 0x00, 0xFE, 0xFF, 0x41, 0x01, 0x00, 0x00, 0xFF, 0xFF,
    ];
    let err = decode(&data, &[Stage::new("FlateDecode")]).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Malformed);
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

// --- Rule `ascii85-overflow-error`: a group above `s8W-!` is an error. ---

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
        predictor: Some(12),
        columns: Some(1),
        colors: Some(1),
        bits_per_component: Some(8),
        ..Default::default()
    };
    let got = decode(ROWS_ZLIB, &[stage("FlateDecode", params)]).unwrap();
    assert_eq!(&*got, &[10, 15], "row 1 is Up of row 0");
}

// --- Rule `predictor-params-error`: predictor parameters out of the range of
// ISO 32000-1 Table 8, or a row size that overflows, are an error. ---

#[test]
fn predictor_defaults() {
    let params = Params {
        predictor: Some(12),
        ..Default::default()
    };
    let got = decode(ROWS_ZLIB, &[stage("FlateDecode", params)]).unwrap();
    assert_eq!(&*got, &[10, 15]);
}

#[test]
fn predictor_params_out_of_range_are_errors() {
    let bad = [
        ("Colors 0", Some(12), Some(0), None, None),
        ("Colors -1", Some(12), Some(-1), None, None),
        ("BitsPerComponent 3", Some(12), None, Some(3), None),
        ("BitsPerComponent 0", Some(12), None, Some(0), None),
        ("BitsPerComponent -8", Some(2), None, Some(-8), None),
        ("Columns 0", Some(12), None, None, Some(0)),
        ("Columns -5", Some(2), None, None, Some(-5)),
        (
            "Columns overflow",
            Some(12),
            Some(4),
            Some(16),
            Some(i64::MAX / 8),
        ),
        ("Predictor 0", Some(0), None, None, None),
        ("Predictor 5", Some(5), None, None, None),
        ("Predictor 16", Some(16), None, None, None),
    ];
    for (label, predictor, colors, bits_per_component, columns) in bad {
        let params = Params {
            predictor,
            colors,
            bits_per_component,
            columns,
            ..Default::default()
        };
        let err = decode(ROWS_ZLIB, &[stage("FlateDecode", params)]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Malformed, "{label}");
    }
}

#[test]
fn predictor_params_are_not_read_with_no_predictor() {
    let params = Params {
        predictor: Some(1),
        colors: Some(0),
        columns: Some(-1),
        ..Default::default()
    };
    let got = decode(ROWS_ZLIB, &[stage("FlateDecode", params)]).unwrap();
    assert_eq!(&*got, &[0, 10, 2, 5]);
}

/// zlib of `data` as one stored block; the Adler-32 is 0 (it is not checked,
/// rule `zlib-ignore-checksum`).
fn stored_zlib(data: &[u8]) -> Vec<u8> {
    let len = u16::try_from(data.len()).unwrap();
    let mut out = vec![0x78, 0x01, 0x01];
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&(!len).to_le_bytes());
    out.extend_from_slice(data);
    out.extend_from_slice(&[0, 0, 0, 0]);
    out
}

// --- Rule `tiff-predictor-depths`: TIFF predictor 2 decodes components of
// 1, 2, 4 and 16 bits, not only 8 (ISO 32000-1 7.4.4.4, TIFF 6.0 section
// 14). ---

/// The rows that TIFF predictor 2 decodes from `encoded`, with the
/// `(Colors, BitsPerComponent, Columns)` of `geometry`.
fn tiff_decode(geometry: (i64, i64, i64), encoded: &[u8]) -> Vec<u8> {
    let (colors, bits, columns) = geometry;
    let params = Params {
        predictor: Some(2),
        colors: Some(colors),
        bits_per_component: Some(bits),
        columns: Some(columns),
        ..Default::default()
    };
    let data = stored_zlib(encoded);
    decode(&data, &[stage("FlateDecode", params)])
        .unwrap()
        .into_owned()
}

#[test]
fn tiff_predictor_all_depths() {
    assert_eq!(tiff_decode((2, 8, 2), &[1, 2, 3, 4]), [1, 2, 4, 6]);
    // 1 bit: each pixel is the XOR of the bits up to it; the pad bits of the
    // row do not change.
    assert_eq!(tiff_decode((1, 1, 6), &[0b1001_0011]), [0b1110_0011]);
    // 2 bits, 2 colors: (1, 2), (3, 3) gives (1, 2), (0, 1).
    assert_eq!(tiff_decode((2, 2, 2), &[0b0110_1111]), [0b0110_0001]);
    // 4 bits: 1, 2, 15 gives 1, 3, 2 (modulo 16), each row on its own.
    assert_eq!(
        tiff_decode((1, 4, 3), &[0x12, 0xF0, 0x11, 0x10]),
        [0x13, 0x20, 0x12, 0x30]
    );
    // 16 bits, big-endian: the carry goes to the high byte, the sum is modulo
    // 65536.
    assert_eq!(
        tiff_decode((1, 16, 3), &[0x00, 0xFF, 0x00, 0x01, 0xFF, 0xFF]),
        [0x00, 0xFF, 0x01, 0x00, 0x00, 0xFF]
    );
    // A partial last row passes through.
    assert_eq!(
        tiff_decode((1, 16, 2), &[0, 1, 0, 1, 0, 1]),
        [0, 1, 0, 2, 0, 1]
    );
}

#[test]
fn unsupported_image_filter() {
    let err = decode(b"data", &[Stage::new("DCTDecode")]).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Unsupported);
    assert!(is_image_filter("DCTDecode"));
}

// Rule `filter-abbreviations-inline-only`: the abbreviated filter names
// (ISO 32000-1 Table 93) are for inline images only; the inline image
// decoder writes them out in full, so this crate knows only the full names.
#[test]
fn abbreviated_filter_names_are_unknown() {
    for name in ["AHx", "A85", "LZW", "Fl", "RL", "CCF"] {
        let err = decode(b"41>", &[Stage::new(name)]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Unsupported, "{name}");
    }
    assert!(!is_image_filter("DCT"));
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

// Rule `no-go-int-wrap-pdf`: `EarlyChange` other than 0 or 1 is an error
// (ISO 32000-1 Table 8).
#[test]
fn lzw_early_change_out_of_range_is_an_error() {
    for early_change in [2, -1, i64::MAX, i64::MIN] {
        let params = Params {
            early_change: Some(early_change),
            ..Default::default()
        };
        let err = decode(&lzw_clear_a_b_eod(), &[stage("LZWDecode", params)]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Malformed, "{early_change}");
    }
}

// --- The contract of the error kinds and the limit. ---

#[test]
fn error_names_the_stage() {
    let err = decode(
        b"zz>",
        &[Stage::new("RunLengthDecode"), Stage::new("ASCIIHexDecode")],
    )
    .unwrap_err();
    assert_eq!((err.stage(), err.kind()), (1, ErrorKind::Malformed));
    assert_eq!(err.to_string(), "filter 1 (ASCIIHexDecode)");
    assert_eq!(err.cause(), &StageError::HexDigit('z'));
    let source = std::error::Error::source(&err).map(ToString::to_string);
    assert_eq!(source.as_deref(), Some("invalid hex digit 'z'"));
}

#[test]
fn limit_is_checked_after_each_stage() {
    let input = [129, 7].repeat(10); // 10 runs of 128 bytes
    assert_eq!(
        decode_with_limit(&input, &[Stage::new("RunLengthDecode")], 1280)
            .unwrap()
            .len(),
        1280
    );
    let err = decode_with_limit(&input, &[Stage::new("RunLengthDecode")], 1279).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::TooLarge);
}

#[test]
fn no_stages_gives_the_input_with_no_copy() {
    let raw = b"abc";
    assert!(
        matches!(decode(raw, &[]).unwrap(), std::borrow::Cow::Borrowed(b) if std::ptr::eq(b, raw))
    );
}
