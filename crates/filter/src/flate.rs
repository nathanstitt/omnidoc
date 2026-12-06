use miniz_oxide::inflate::core::inflate_flags::{
    TINFL_FLAG_HAS_MORE_INPUT, TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
};
use miniz_oxide::inflate::core::{decompress, DecompressorOxide};
use miniz_oxide::inflate::TINFLStatus;

use crate::{malformed, ErrorKind, StageError};

/// How a raw deflate stream ended.
enum End {
    /// The last block was complete.
    Stream,
    /// The input ended before the stream did.
    Truncated,
    Corrupt(String),
    TooLarge,
}

/// Inflates zlib or raw deflate data. Most PDFs have a zlib header; some
/// producers omit it, so data with no zlib header is read as raw deflate.
///
/// A truncated stream is not an error: the bytes decoded so far are the
/// result, because many real PDFs have a `/Length` that is a little short.
///
/// The Adler-32 trailer of a zlib stream is not read: real files have wrong
/// checksums, and pdf.js and MuPDF ignore it also. The data after the zlib
/// header is decoded one time; a corrupt stream is an error.
pub(crate) fn flate_decode(data: &[u8], limit: u64) -> Result<Vec<u8>, StageError> {
    if data.is_empty() {
        return Ok(Vec::new());
    }
    let (body, kind) = if zlib_header_ok(data) {
        (&data[2..], "flate")
    } else {
        (data, "flate(raw)")
    };
    match inflate(body, limit) {
        (_, End::TooLarge) => Err(too_large(limit)),
        (_, End::Corrupt(e)) => malformed(format!("{kind}: {e}")),
        (out, End::Stream | End::Truncated) => Ok(out),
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
                return (out, End::Stream);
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

#[cfg(test)]
mod tests {
    use super::*;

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
