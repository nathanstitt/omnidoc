//! HEIF (HEIC) still images: the container, the HEVC decode of the primary
//! item (one coded image or a grid of tiles), the alpha plane, the colour
//! conversion and the orientation. Port of Go `pkg/heif`.

mod boxes;
mod color;
mod decode;
mod meta;
mod props;

use meta::{check_decodable, parse_container, Container, Item, MAX_DIM, MAX_PIXELS};

/// Why an image did not decode.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The container is not valid: the condition that fails.
    #[error("invalid container: {0}")]
    Invalid(&'static str),
    /// A count or a field of the container has a value that is not valid.
    #[error("invalid container: {what} {value}")]
    InvalidValue { what: &'static str, value: u64 },
    /// The data ends inside a box header.
    #[error("invalid container: truncated box header at offset {offset}")]
    TruncatedBoxHeader { offset: usize },
    /// A box has a size that is not valid.
    #[error("invalid container: box size {size} at offset {offset}")]
    BoxSize { size: u64, offset: usize },
    /// A box is larger than the data that holds it.
    #[error(
        "invalid container: box {box_type} of size {size} at offset {offset} overruns the data"
    )]
    BoxOverrun {
        box_type: String,
        size: u64,
        offset: usize,
    },
    /// The data ends inside the named box.
    #[error("invalid container: truncated {0} box")]
    Truncated(&'static str),
    /// An item is not valid: the condition that fails.
    #[error("invalid container: item {id} {problem}")]
    Item { id: u32, problem: &'static str },
    /// An extent of an item is outside the data.
    #[error("invalid container: item {id} extent {start}..{end} beyond the data")]
    Extent { id: u32, start: u64, end: u64 },
    /// A referenced item (the primary item, a grid tile) is not there.
    #[error("invalid container: {role} item {id} not found")]
    ItemNotFound { role: &'static str, id: u32 },
    /// The number of tile references does not match the grid.
    #[error("invalid container: grid {columns}x{rows} with {tiles} tile references")]
    GridTiles {
        columns: usize,
        rows: usize,
        tiles: usize,
    },
    /// The alpha plane is smaller than the image.
    #[error("invalid container: alpha plane {alpha_width}x{alpha_height} smaller than the image {width}x{height}")]
    AlphaSize {
        alpha_width: usize,
        alpha_height: usize,
        width: usize,
        height: usize,
    },
    /// The decoder panicked on damaged data.
    #[error("invalid container: the decoder panicked")]
    Panic,
    /// The file uses a feature that this decoder does not have.
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
    /// A version or a method of the container that this decoder does not
    /// read.
    #[error("unsupported: {what} {value}")]
    UnsupportedValue { what: &'static str, value: u64 },
    /// A four-character type (a brand, a handler, an item type) that this
    /// decoder does not read.
    #[error("unsupported: {what} {four_cc:?}")]
    UnsupportedType { what: &'static str, four_cc: String },
    /// An item that this decoder does not read: the reason.
    #[error("unsupported: item {id} {problem}")]
    UnsupportedItem { id: u32, problem: &'static str },
    /// An image larger than the size limits.
    #[error("unsupported: image {width}x{height} exceeds the size limits")]
    TooLarge { width: u64, height: u64 },
    /// The HEVC bitstream of an item did not decode.
    #[error("hevc bitstream")]
    Hevc(#[from] omnidoc_hevc::Error),
}

impl Error {
    /// The file is valid, but uses a feature that this decoder does not
    /// have.
    pub fn is_unsupported(&self) -> bool {
        match self {
            Error::Unsupported(_)
            | Error::UnsupportedValue { .. }
            | Error::UnsupportedType { .. }
            | Error::UnsupportedItem { .. }
            | Error::TooLarge { .. } => true,
            Error::Hevc(e) => e.is_unsupported(),
            _ => false,
        }
    }
}

/// The text of a four-character code, for an error.
pub(crate) fn four_cc(code: &[u8]) -> String {
    String::from_utf8_lossy(code).into_owned()
}

/// A decoded image with straight alpha: 8 bits for a channel, or 16 for an
/// image of more than 8 bits (Go `NRGBA` and `NRGBA64`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Image {
    Rgba8 {
        width: usize,
        height: usize,
        data: Vec<u8>,
    },
    Rgba16 {
        width: usize,
        height: usize,
        data: Vec<u16>,
    },
}

/// The display size of the primary image (Go `configDims`).
fn config_dims(c: &Container<'_>, primary: &Item) -> Result<(usize, usize), Error> {
    let (mut width, mut height) = match (&primary.ispe, primary.item_type.as_slice()) {
        (Some(ispe), _) => (ispe.width, ispe.height),
        (None, b"grid") => {
            let g = meta::parse_grid_body(&c.payload(primary)?)?;
            (g.width, g.height)
        }
        _ => {
            return Err(Error::Item {
                id: primary.id,
                problem: "has no ispe property",
            })
        }
    };
    if let Some(cl) = primary.clap {
        let whole = |n: u32, d: u32| (d != 0 && n.is_multiple_of(d)).then(|| n / d);
        if let Some(cw) = whole(cl.width_n, cl.width_d).filter(|&v| v > 0 && v <= width) {
            width = cw;
        }
        if let Some(ch) = whole(cl.height_n, cl.height_d).filter(|&v| v > 0 && v <= height) {
            height = ch;
        }
    }
    if primary.irot == 1 || primary.irot == 3 {
        std::mem::swap(&mut width, &mut height);
    }
    if width == 0 || height == 0 {
        return Err(Error::Invalid("zero image dimension"));
    }
    if width > MAX_DIM || height > MAX_DIM || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(Error::TooLarge {
            width: u64::from(width),
            height: u64::from(height),
        });
    }
    Ok((width as usize, height as usize))
}

fn decode_inner(data: &[u8]) -> Result<Image, Error> {
    let c = parse_container(data)?;
    let primary = c.primary()?;
    check_decodable(primary)?;
    config_dims(&c, primary)?;
    let planes = c.decode_planes(primary)?;
    let alpha = c.decode_alpha(primary.id, planes.width, planes.height)?;
    Ok(color::to_image(&planes, alpha, primary))
}

/// The size of the primary image, without a decode (Go `DecodeConfig`).
pub fn config(data: &[u8]) -> Result<(usize, usize), Error> {
    let inner = || {
        let c = parse_container(data)?;
        let primary = c.primary()?;
        check_decodable(primary)?;
        config_dims(&c, primary)
    };
    match std::panic::catch_unwind(inner) {
        Ok(result) => result,
        Err(_) => Err(Error::Panic),
    }
}

/// Decodes the primary image of a HEIF file. A defect in the decoder that
/// a damaged file reaches (an index out of range) is a [`Error::Panic`]
/// error.
pub fn decode(data: &[u8]) -> Result<Image, Error> {
    match std::panic::catch_unwind(|| decode_inner(data)) {
        Ok(result) => result,
        Err(_) => Err(Error::Panic),
    }
}
