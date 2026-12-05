//! Raw deflate into one non-wrapping buffer, so a match distance before the
//! start of the output is an error, as in Go `compress/flate`.

use miniz_oxide::inflate::core::inflate_flags::{
    TINFL_FLAG_HAS_MORE_INPUT, TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
};
use miniz_oxide::inflate::core::{decompress, DecompressorOxide};
use miniz_oxide::inflate::TINFLStatus;

/// How the inflate ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// The last block ended; `consumed` input bytes were used.
    Stream {
        consumed: usize,
    },
    /// The output reached the requested length.
    Full,
    /// The input ended before the stream did.
    Truncated,
    Corrupt,
}

/// Inflates the raw deflate stream `data` to `want` bytes of output at
/// most. On an error, the output is the bytes decoded before it.
pub fn inflate(data: &[u8], want: u64) -> (Vec<u8>, End) {
    let cap = usize::try_from(want).unwrap_or(usize::MAX);
    let mut d = Box::<DecompressorOxide>::default();
    let mut out = vec![
        0u8;
        data.len()
            .saturating_mul(4)
            .clamp(1024, cap.max(1024))
            .min(cap)
    ];
    let (mut in_pos, mut out_pos) = (0, 0);
    loop {
        let flags = TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF | TINFL_FLAG_HAS_MORE_INPUT;
        let (status, consumed, written) =
            decompress(&mut d, &data[in_pos..], &mut out, out_pos, flags);
        in_pos += consumed;
        out_pos += written;
        match status {
            TINFLStatus::Done => {
                out.truncate(out_pos);
                return (out, End::Stream { consumed: in_pos });
            }
            TINFLStatus::HasMoreOutput => {
                if out.len() >= cap {
                    out.truncate(out_pos);
                    return (out, End::Full);
                }
                let grown = out.len().saturating_mul(2).min(cap);
                out.resize(grown, 0);
            }
            TINFLStatus::FailedCannotMakeProgress | TINFLStatus::NeedsMoreInput => {
                out.truncate(out_pos);
                return (out, End::Truncated);
            }
            _ => {
                out.truncate(out_pos);
                return (out, End::Corrupt);
            }
        }
    }
}
