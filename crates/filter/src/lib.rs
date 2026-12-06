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

/// The class of a filter error, for a caller that branches on it.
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

/// A filter error: the stage that failed, and the cause as the source.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("filter {stage} ({filter})")]
pub struct Error {
    stage: usize,
    filter: String,
    #[source]
    cause: StageError,
}

impl Error {
    pub fn kind(&self) -> ErrorKind {
        self.cause.kind()
    }

    /// The index of the stage that failed.
    pub fn stage(&self) -> usize {
        self.stage
    }

    /// Why the stage failed.
    pub fn cause(&self) -> &StageError {
        &self.cause
    }
}

/// Why one filter stage failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum StageError {
    /// The filter is not one that this crate decodes.
    #[error("unsupported filter")]
    Unsupported,
    /// The filter is an image codec, which is decoded when the image is
    /// drawn (see [`is_image_filter`]).
    #[error("image filter, decoded when the image is drawn")]
    ImageFilter,
    /// The output is larger than the limit.
    #[error("decoded stream exceeds the limit of {limit} bytes")]
    TooLarge { limit: u64 },
    /// A CCITT fax stream is malformed.
    #[error("malformed ccitt fax data")]
    Ccitt(#[source] CcittError),
    /// A deflate stream is corrupt. `raw` is true for a stream with no zlib
    /// header.
    #[error("corrupt deflate stream")]
    Deflate { raw: bool },
    /// An ASCIIHex stream has a byte that is not a hex digit.
    #[error("invalid hex digit {0:?}")]
    HexDigit(char),
    /// An ASCII85 group has a value above 2^32 - 1.
    #[error("ascii85 group value above 2^32 - 1")]
    Ascii85Overflow,
    /// An ASCII85 stream has a byte out of the range `!`..=`u`.
    #[error("ascii85 byte {0:?} out of range")]
    Ascii85Byte(char),
    /// An ASCII85 stream ends with a group of one byte.
    #[error("ascii85 final group of length 1")]
    Ascii85FinalGroup,
    /// The LZW `EarlyChange` parameter is not 0 or 1.
    #[error("lzw early change {0} is not 0 or 1")]
    LzwEarlyChange(i64),
    /// An LZW code is not in the table.
    #[error("lzw code {code} not in the table of size {table_len}")]
    LzwCode { code: usize, table_len: usize },
    /// The `Predictor` parameter is not 1, 2 or 10 to 15.
    #[error("unknown predictor {0}")]
    Predictor(i64),
    /// The `Colors` parameter of a predictor is below 1.
    #[error("predictor colors {0} below 1")]
    PredictorColors(i64),
    /// The `BitsPerComponent` parameter of a predictor is not 1, 2, 4, 8 or
    /// 16.
    #[error("predictor bits per component {0} is not 1, 2, 4, 8 or 16")]
    PredictorBits(i64),
    /// The `Columns` parameter of a predictor is below 1.
    #[error("predictor columns {0} below 1")]
    PredictorColumns(i64),
    /// The row size of a predictor overflows.
    #[error("predictor row size overflows")]
    PredictorRowSize,
    /// A PNG predictor row has an unknown filter type.
    #[error("unknown png filter type {0}")]
    PngFilter(u8),
}

impl StageError {
    pub fn kind(&self) -> ErrorKind {
        match self {
            StageError::Unsupported | StageError::ImageFilter => ErrorKind::Unsupported,
            StageError::TooLarge { .. } => ErrorKind::TooLarge,
            StageError::Ccitt(_) => ErrorKind::Ccitt,
            _ => ErrorKind::Malformed,
        }
    }
}

/// Why a CCITT fax stream did not decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CcittError {
    /// The `Columns` parameter is above 2^20.
    #[error("implausible column count {0}")]
    Columns(i64),
    /// The stream has no complete row.
    #[error("no rows decoded")]
    NoRows,
    /// A 2D row has more changes than its width allows.
    #[error("2d row overflow")]
    RowOverflow,
    /// The data ends inside a 2D mode code.
    #[error("truncated 2d mode code")]
    TruncatedMode,
    /// A 2D mode code is not valid.
    #[error("invalid 2d mode code")]
    InvalidMode,
    /// A run is longer than 2^24 pixels.
    #[error("run length overflow")]
    RunOverflow,
    /// The data ends inside a run code.
    #[error("truncated run code")]
    TruncatedRunCode,
    /// A run code is not valid.
    #[error("invalid run code")]
    InvalidRunCode,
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
        let fail = |cause: StageError| Error {
            stage: i,
            filter: st.name.clone(),
            cause,
        };
        let out = decode_stage(&data, st, limit).map_err(fail)?;
        let len = out.as_ref().map_or(data.len(), Vec::len);
        if len as u64 > limit {
            return Err(fail(StageError::TooLarge { limit }));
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
        name if is_image_filter(name) => Err(StageError::ImageFilter),
        _ => Err(StageError::Unsupported),
    }
}

/// Reports whether the named filter is an image codec that [`decode`] leaves
/// encoded (it is decoded when the image is drawn).
pub fn is_image_filter(name: &str) -> bool {
    matches!(name, "DCTDecode" | "DCT" | "JPXDecode" | "JBIG2Decode")
}
