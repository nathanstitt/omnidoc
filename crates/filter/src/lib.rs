//! PDF stream filters: Flate, LZW, ASCIIHex, ASCII85, RunLength, CCITTFax
//! and the PNG/TIFF predictors.
//!
//! Port of Go `pkg/internal/filter`. `DecodeJBIG2` is not ported yet; it
//! belongs to the image path.

mod ascii;
mod ccitt;
mod flate;
mod lzw;
mod predictor;

use std::borrow::Cow;
use std::fmt;

/// The class of a filter error. Callers branch on this (Go: `errors.Is` with
/// `ErrUnsupported`, `ErrTooLarge`, `ErrCCITT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The stream uses a filter that this crate does not decode. This
    /// includes the image filters (see [`is_image_filter`]).
    Unsupported,
    /// The stream decodes to more than the size limit.
    TooLarge,
    /// A CCITT fax stream is malformed.
    Ccitt,
    /// The data of a stage is malformed.
    Malformed,
}

/// A filter error: the stage that failed and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    stage: usize,
    filter: String,
    kind: ErrorKind,
    message: String,
}

impl Error {
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// The index of the stage that failed.
    pub fn stage(&self) -> usize {
        self.stage
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "filter {} ({}): {}",
            self.stage, self.filter, self.message
        )
    }
}

impl std::error::Error for Error {}

/// An error of one stage, before the stage position is added.
pub(crate) type StageError = (ErrorKind, String);

pub(crate) fn malformed<T>(message: impl Into<String>) -> Result<T, StageError> {
    Err((ErrorKind::Malformed, message.into()))
}

/// The optional `DecodeParms` of one filter stage. `None` means "not
/// specified": the decoder uses the PDF default. The values come from the
/// file; a value out of the range of ISO 32000-1 Table 8 is an error of the
/// stage.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Params {
    /// 1 = none (the default), 2 = TIFF, 10..=15 = PNG. Applies to Flate and
    /// LZW.
    pub predictor: Option<i64>,
    /// Default 1.
    pub colors: Option<i64>,
    /// Default 8.
    pub bits_per_component: Option<i64>,
    /// Default 1.
    pub columns: Option<i64>,
    /// LZW `EarlyChange`. `None` is the PDF default (1).
    pub early_change: Option<i64>,
    /// The parameters of a `CCITTFaxDecode` stage. `None` gives the defaults
    /// with `Columns` 1728.
    pub ccitt: Option<CcittParams>,
}

/// The `CCITTFaxDecode` parameters (PDF 32000-1 Table 11). A zero value means
/// "not specified".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CcittParams {
    /// `K < 0`: two-dimensional (Group 4). `K = 0`: one-dimensional (Group 3
    /// 1D). `K > 0`: mixed (Group 3 2D).
    pub k: i64,
    /// The width in pixels. Zero or less is the default, 1728.
    pub columns: i64,
    /// The height in pixels. Zero or less: decode to the end of the data.
    pub rows: i64,
    /// If false (the default), a 0 bit of the output is black.
    pub black_is_1: bool,
    /// Each encoded row starts on a byte boundary.
    pub encoded_byte_align: bool,
    /// An end-of-block pattern ends the stream. The decoder stops at such a
    /// pattern in each case (as the Go decoder does); it does not read this.
    pub end_of_block: bool,
}

/// One filter of a chain: the filter name (no leading slash) and its
/// parameters.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Stage {
    pub name: String,
    pub params: Params,
}

impl Stage {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            params: Params::default(),
        }
    }
}

/// The limit on the output of a decoded stream. A compression filter expands,
/// so the decoded size is a number that the file controls: a 2.9 MB PDF with a
/// flate bomb decoded to 2 GB. 512 MB is far above a legitimate stream.
pub const MAX_DECODED_SIZE: u64 = 512 << 20;

/// Applies a chain of filters to raw stream bytes, with the limit
/// [`MAX_DECODED_SIZE`]. See [`decode_with_limit`].
pub fn decode<'a>(raw: &'a [u8], stages: &[Stage]) -> Result<Cow<'a, [u8]>, Error> {
    decode_with_limit(raw, stages, MAX_DECODED_SIZE)
}

/// Applies a chain of filters in order. The image filters (DCT, JPX, JBIG2)
/// are not decoded here; see [`is_image_filter`].
///
/// The size is checked after each stage, so a chain cannot expand past
/// `limit` in steps. The Flate decoder also stops at the limit while it
/// reads, so it does not allocate the output of a bomb.
///
/// (Go has the limit in a package variable that a test hook changes. Here it
/// is a parameter.)
pub fn decode_with_limit<'a>(
    raw: &'a [u8],
    stages: &[Stage],
    limit: u64,
) -> Result<Cow<'a, [u8]>, Error> {
    let mut data = Cow::Borrowed(raw);
    for (i, st) in stages.iter().enumerate() {
        let fail = |(kind, message): StageError| Error {
            stage: i,
            filter: st.name.clone(),
            kind,
            message,
        };
        let out = decode_stage(&data, st, limit).map_err(fail)?;
        let len = out.as_ref().map_or(data.len(), Vec::len);
        if len as u64 > limit {
            return Err(fail((
                ErrorKind::TooLarge,
                format!("decoded stream too large: {len} bytes exceeds the {limit}-byte limit"),
            )));
        }
        if let Some(out) = out {
            data = Cow::Owned(out);
        }
    }
    Ok(data)
}

/// Decodes one stage. `None` means that the stage gives its input back
/// unchanged (Go returns the same slice).
fn decode_stage(data: &[u8], st: &Stage, limit: u64) -> Result<Option<Vec<u8>>, StageError> {
    match st.name.as_str() {
        "FlateDecode" | "Fl" => {
            let out = flate::flate_decode(data, limit)?;
            Ok(Some(predictor::apply(out, &st.params)?))
        }
        "LZWDecode" | "LZW" => {
            let out = lzw::lzw_decode(data, st.params.early_change.unwrap_or(1))?;
            Ok(Some(predictor::apply(out, &st.params)?))
        }
        "ASCIIHexDecode" | "AHx" => ascii::ascii_hex_decode(data).map(Some),
        "ASCII85Decode" | "A85" => ascii::ascii85_decode(data).map(Some),
        "RunLengthDecode" | "RL" => Ok(Some(ascii::run_length_decode(data))),
        // The result is packed 1-bit rows, which the image decoder reads as
        // a 1-bit DeviceGray image.
        "CCITTFaxDecode" | "CCF" => {
            ccitt::ccitt_decode(data, st.params.ccitt.as_ref(), limit).map(Some)
        }
        name if is_image_filter(name) => Err((
            ErrorKind::Unsupported,
            format!("unsupported filter: {name} is an image filter; decode at draw time"),
        )),
        name => Err((
            ErrorKind::Unsupported,
            format!("unsupported filter: {name}"),
        )),
    }
}

/// Reports whether the named filter is an image codec that [`decode`] leaves
/// encoded (it is decoded when the image is drawn).
pub fn is_image_filter(name: &str) -> bool {
    matches!(name, "DCTDecode" | "DCT" | "JPXDecode" | "JBIG2Decode")
}
