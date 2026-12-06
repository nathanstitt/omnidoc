//! The `--crop` and `--crop-size` flags.

use omnidoc::crop::{Options, Strategy};

/// A "WxH" pixel size; both must be positive.
///
/// The size takes exactly one separator (`x` or `X`), so "x20x30" and
/// "20xx30" are errors (rule `crop-size-strict`, `docs/port/PORTING.md`).
fn parse_crop_size(s: &str) -> Result<(u32, u32), String> {
    let q = format!("{s:?}");
    let parts: Vec<&str> = s.split(['x', 'X']).collect();
    let [w, h] = parts[..] else {
        return Err(format!("--crop-size {q}: want WxH, e.g. 720x720"));
    };
    let positive = |v: &str| match v.parse::<i64>() {
        Ok(n) if n > 0 => Some(u32::try_from(n).unwrap_or(u32::MAX)),
        _ => None,
    };
    let w = positive(w).ok_or(format!("--crop-size {q}: width must be a positive integer"))?;
    let h = positive(h).ok_or(format!(
        "--crop-size {q}: height must be a positive integer"
    ))?;
    Ok((w, h))
}

/// The strategy of `--crop`, in any case, with its synonyms ("centre",
/// "top", "bottom", "right", "left", "smart").
fn parse_crop_strategy(s: &str) -> Result<Strategy, String> {
    match omnidoc_xml::case::to_lower(s.trim()).as_str() {
        "center" | "centre" => Ok(Strategy::Center),
        "north" | "top" => Ok(Strategy::North),
        "south" | "bottom" => Ok(Strategy::South),
        "east" | "right" => Ok(Strategy::East),
        "west" | "left" => Ok(Strategy::West),
        "saliency" | "smart" => Ok(Strategy::Saliency),
        _ => Err(format!(
            "--crop {s:?}: want center, north, south, east, west or saliency"
        )),
    }
}

/// The crop options of `--crop` and `--crop-size`: the two flags go
/// together; none is no crop.
pub(crate) fn crop_options(mode: &str, size: &str) -> Result<Option<Options>, String> {
    if mode.is_empty() && size.is_empty() {
        return Ok(None);
    }
    if mode.is_empty() || size.is_empty() {
        return Err("--crop and --crop-size must be given together".into());
    }
    let strategy = parse_crop_strategy(mode)?;
    let (width, height) = parse_crop_size(size)?;
    Ok(Some(Options {
        strategy,
        width,
        height,
        ..Default::default()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(parse_crop_size("720x480"), Ok((720, 480)));
        assert_eq!(parse_crop_size("7X4"), Ok((7, 4)));
        assert_eq!(parse_crop_size("+7x4"), Ok((7, 4)));
        assert!(parse_crop_size("x7x4").unwrap_err().contains("want WxH"));
        assert!(parse_crop_size("7xx4").unwrap_err().contains("want WxH"));
        assert!(parse_crop_size("7").unwrap_err().contains("want WxH"));
        assert!(parse_crop_size("-1x4").unwrap_err().contains("width"));
        assert!(parse_crop_size("1x0").unwrap_err().contains("height"));
        assert!(parse_crop_size(" 1x2").unwrap_err().contains("width"));
    }

    #[test]
    fn strategies() {
        assert_eq!(parse_crop_strategy(" Centre "), Ok(Strategy::Center));
        assert_eq!(parse_crop_strategy("LEFT"), Ok(Strategy::West));
        assert_eq!(parse_crop_strategy("bottom"), Ok(Strategy::South));
        assert_eq!(parse_crop_strategy("right"), Ok(Strategy::East));
        assert_eq!(parse_crop_strategy("top"), Ok(Strategy::North));
        assert!(parse_crop_strategy("rect").is_err());
        assert_eq!(crop_options("", ""), Ok(None));
    }
}
