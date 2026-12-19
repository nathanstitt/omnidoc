//! The default column width that Excel derives from the default font.

use crate::Font;

/// `baseColWidth` when the sheet gives none.
pub(crate) const DEFAULT_BASE_COL_WIDTH: i64 = 8;

const DEFAULT_FONT_SIZE: f64 = 11.0;

/// The width of the widest digit as a part of the em, for the fonts that
/// workbooks use (the advance of `0` over units per em).
fn digit_width_em(name: &str) -> Option<f64> {
    Some(match name {
        "calibri" | "carlito" => 1038.0 / 2048.0,
        "arial" | "helvetica" | "liberation sans" | "arimo" => 1139.0 / 2048.0,
        "times new roman" | "liberation serif" | "tinos" => 1024.0 / 2048.0,
        "courier new" | "liberation mono" | "cousine" => 1229.0 / 2048.0,
        "cambria" | "caladea" => 517.0 / 1000.0,
        "verdana" => 1302.0 / 2048.0,
        "tahoma" => 1118.0 / 2048.0,
        "georgia" => 1257.0 / 2048.0,
        "trebuchet ms" => 1074.0 / 2048.0,
        "comic sans ms" => 1250.0 / 2048.0,
        "roboto" => 1151.0 / 2048.0,
        "open sans" => 1171.0 / 2048.0,
        _ => return None,
    })
}

/// The widest digit of the font in pixels at 96 DPI, at least 1.
fn max_digit_width_px(f: &Font) -> f64 {
    let size = if f.size <= 0.0 {
        DEFAULT_FONT_SIZE
    } else {
        f.size
    };
    let name = omnidoc_xml::case::to_lower(f.name.trim());
    let ratio = digit_width_em(&name).unwrap_or(1038.0 / 2048.0);
    let px = (size * 96.0 / 72.0 * ratio).round();
    // Not `max`: a NaN size gives a NaN width.
    if px < 1.0 {
        1.0
    } else {
        px
    }
}

/// The default column width in character units for `base_col_width`
/// digits and the default font: the digits and 5 pixels of padding,
/// rounded up to 8 pixels.
pub fn default_col_width_for(base_col_width: i64, default_font: &Font) -> f64 {
    derived_default_col_width(base_col_width, default_font)
}

pub(crate) fn derived_default_col_width(base_col_width: i64, default_font: &Font) -> f64 {
    let mdw = max_digit_width_px(default_font);
    let px = base_col_width as f64 * mdw + 5.0;
    let px = (px / 8.0).ceil() * 8.0;
    (px / mdw * 256.0).floor() / 256.0
}

/// Whether `width` is the default column width `default`, also as the
/// editor writes it (`numfmt::general`, which may round).
pub(crate) fn is_default_width(width: f64, default: f64) -> bool {
    width == default
        || omnidoc_xml::number::parse_float(&crate::numfmt::general(default)) == Some(width)
}

/// The default row height of Excel for the default font: 12.75 pt for
/// Arial 10, else 15 pt (the height of Calibri 11, the default of Excel).
pub(crate) fn excel_default_row_height(f: &Font) -> f64 {
    if omnidoc_xml::case::equal_fold(f.name.trim(), "arial") && f.size == 10.0 {
        12.75
    } else {
        15.0
    }
}
