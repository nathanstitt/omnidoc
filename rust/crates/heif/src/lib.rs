//! HEIF (HEIC) still images: the container, the HEVC decode of the primary
//! item (one coded image or a grid of tiles), the alpha plane, the colour
//! conversion and the orientation. Port of Go `pkg/heif`.

mod boxes;
mod color;
mod decode;
mod meta;
mod props;

use meta::{check_decodable, parse_container, Container, Item, MAX_DIM, MAX_PIXELS};

/// Why an image did not decode. Go has the sentinels of `pkg/heif` and
/// those of the HEVC decoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Invalid(String),
    Unsupported(String),
    Hevc(omnidoc_hevc::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Invalid(what) => write!(f, "heif: invalid container: {what}"),
            Error::Unsupported(what) => write!(f, "heif: unsupported: {what}"),
            Error::Hevc(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<omnidoc_hevc::Error> for Error {
    fn from(e: omnidoc_hevc::Error) -> Error {
        Error::Hevc(e)
    }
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
            return Err(Error::Invalid(format!(
                "item {} has no ispe property",
                primary.id
            )))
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
        return Err(Error::Invalid("zero image dimension".into()));
    }
    if width > MAX_DIM || height > MAX_DIM || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(Error::Unsupported(format!(
            "image {width}x{height} exceeds size limits"
        )));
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
        Err(_) => Err(Error::Invalid("panic during decode".into())),
    }
}

/// Decodes the primary image of a HEIF file. A defect in the decoder that
/// a damaged file reaches (an index out of range) is an `Invalid` error,
/// as in Go, which recovers its panics here.
pub fn decode(data: &[u8]) -> Result<Image, Error> {
    match std::panic::catch_unwind(|| decode_inner(data)) {
        Ok(result) => result,
        Err(_) => Err(Error::Invalid("panic during decode".into())),
    }
}
