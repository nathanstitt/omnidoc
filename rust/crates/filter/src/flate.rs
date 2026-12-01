use miniz_oxide::inflate::core::inflate_flags::{
    TINFL_FLAG_HAS_MORE_INPUT, TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
};
use miniz_oxide::inflate::core::{decompress, DecompressorOxide};
use miniz_oxide::inflate::TINFLStatus;

use crate::{malformed, ErrorKind, StageError};

/// How a raw deflate stream ended.
enum End {
    /// The last block was complete; `consumed` input bytes were used.
    Stream {
        consumed: usize,
    },
    /// The input ended before the stream did.
    Truncated,
    Corrupt(String),
    TooLarge,
}

/// Inflates zlib or raw deflate data. Most PDFs have a zlib header; some
/// producers omit it, so raw deflate is the fallback.
///
/// A truncated stream is not an error: the bytes decoded so far are the
/// result, because many real PDFs have a `/Length` that is a little short.
pub(crate) fn flate_decode(data: &[u8], limit: u64) -> Result<Vec<u8>, StageError> {
    if data.is_empty() {
        return Ok(Vec::new());
    }
    if !zlib_header_ok(data) {
        return raw_deflate(data, limit);
    }
    let (out, end) = inflate(&data[2..], limit);
    let zlib_error = match end {
        End::TooLarge => return Err(too_large(limit)),
        End::Truncated => return Ok(out),
        End::Stream { consumed } => match data[2 + consumed..].first_chunk::<4>() {
            // A missing checksum is a truncation.
            None => return Ok(out),
            Some(sum) if u32::from_be_bytes(*sum) == adler32(&out) => return Ok(out),
            Some(_) => "zlib: invalid checksum".to_string(),
        },
        End::Corrupt(e) => e,
    };
    // A zlib error: the header was possibly not a header. Try raw deflate, and
    // report the zlib error if that fails also.
    match raw_deflate(data, limit) {
        Ok(out) => Ok(out),
        Err(_) => malformed(format!("flate: {zlib_error}")),
    }
}

fn raw_deflate(data: &[u8], limit: u64) -> Result<Vec<u8>, StageError> {
    match inflate(data, limit) {
        (_, End::TooLarge) => Err(too_large(limit)),
        (_, End::Corrupt(e)) => malformed(format!("flate(raw): {e}")),
        (out, End::Stream { .. } | End::Truncated) => Ok(out),
    }
}

fn too_large(limit: u64) -> StageError {
    (
        ErrorKind::TooLarge,
        format!("decoded stream too large: exceeds the {limit}-byte limit"),
    )
}

/// The header test of Go `compress/zlib`: deflate method, window of 32 KiB at
/// most, a valid check value, and no preset dictionary.
fn zlib_header_ok(data: &[u8]) -> bool {
    let [cmf, flg, ..] = *data else { return false };
    cmf & 0x0F == 8
        && cmf >> 4 <= 7
        && (u16::from(cmf) << 8 | u16::from(flg)) % 31 == 0
        && flg & 0x20 == 0
}

/// Inflates a raw deflate stream. The output stops one byte past `limit`, so
/// the memory of a bomb is never allocated.
///
/// The output is one non-wrapping buffer, so a match distance that points
/// before the start of the output is an error, as it is in Go. (The streaming
/// decoder of `flate2` copies from a zero-filled window and gives no error.)
fn inflate(data: &[u8], limit: u64) -> (Vec<u8>, End) {
    let cap = usize::try_from(limit.saturating_add(1)).unwrap_or(usize::MAX);
    let mut d = Box::<DecompressorOxide>::default();
    let mut out = vec![
        0u8;
        data.len()
            .saturating_mul(2)
            .clamp(1024, cap.max(1024))
            .min(cap)
    ];
    let (mut in_pos, mut out_pos) = (0, 0);
    loop {
        // "Has more input" stops the decoder at the end of the data. Without
        // it the decoder reads zero bits past the end and can emit one more
        // symbol that is not in the stream.
        let flags = TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF | TINFL_FLAG_HAS_MORE_INPUT;
        let (status, consumed, written) =
            decompress(&mut d, &data[in_pos..], &mut out, out_pos, flags);
        in_pos += consumed;
        out_pos += written;
        match status {
            TINFLStatus::Done => {
                if out_pos as u64 > limit {
                    return (Vec::new(), End::TooLarge);
                }
                out.truncate(out_pos);
                return (out, End::Stream { consumed: in_pos });
            }
            TINFLStatus::HasMoreOutput => {
                if out.len() >= cap {
                    return (Vec::new(), End::TooLarge);
                }
                let grown = out.len().saturating_mul(2).min(cap);
                out.resize(grown, 0);
            }
            // All the input is given in the first call, so "needs more
            // input" is the end of the data.
            TINFLStatus::FailedCannotMakeProgress | TINFLStatus::NeedsMoreInput => {
                out.truncate(out_pos);
                return (out, End::Truncated);
            }
            other => {
                return (
                    Vec::new(),
                    End::Corrupt(format!("corrupt deflate stream ({other:?})")),
                )
            }
        }
    }
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let (mut a, mut b) = (1u32, 0u32);
    // 5552 is the largest block for which `b` cannot overflow.
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        a %= MOD;
        b %= MOD;
    }
    b << 16 | a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adler32_known_value() {
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        assert_eq!(adler32(b""), 1);
    }

    #[test]
    fn header_rules() {
        assert!(zlib_header_ok(&[0x78, 0x9C]));
        assert!(zlib_header_ok(&[0x78, 0x01]));
        assert!(!zlib_header_ok(&[0x78]));
        assert!(!zlib_header_ok(&[0x78, 0x9D]), "bad check value");
        assert!(!zlib_header_ok(&[0x78, 0xBB]), "preset dictionary");
        assert!(!zlib_header_ok(&[0x88, 0x1C]), "window too large");
    }
}
