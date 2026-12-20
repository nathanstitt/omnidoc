//! The frontends that build an HTML document (plain text, CSV, TSV, a
//! raster image) and the SVG frontend (one vector page).

use std::sync::Arc;

use omnidoc_layout::{Item, Page, Pages, VectorItem};
use omnidoc_xml::escape::Escape;

use crate::error::{Error, Repr};
use crate::format::Format;
use crate::gzip;
use crate::image_config::decode_config;

const BOM: &[u8] = b"\xef\xbb\xbf";

/// Appends `s` to `out` with `&`, `<` and `>` escaped: the text of the
/// HTML that a reader builds.
pub(crate) fn escape_into(out: &mut Vec<u8>, s: &[u8]) {
    Escape::MARKUP_TEXT.escape_bytes_into(out, s);
}

/// `s` as valid UTF-8: each run of bytes that are not UTF-8 becomes one
/// replacement character (U+FFFD).
fn to_valid_utf8(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut invalid = false;
    for chunk in s.utf8_chunks() {
        let valid = chunk.valid();
        if !valid.is_empty() {
            out.extend_from_slice(valid.as_bytes());
            invalid = false;
        }
        if !chunk.invalid().is_empty() && !invalid {
            out.extend_from_slice("\u{FFFD}".as_bytes());
            invalid = true;
        }
    }
    out
}

/// An HTML document with the text in a `<pre>`.
pub(crate) fn text_to_html(data: &[u8]) -> Vec<u8> {
    let s = data.strip_prefix(BOM).unwrap_or(data);
    let mut lf = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'\r' {
            lf.push(b'\n');
            if s.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
        } else {
            lf.push(s[i]);
        }
        i += 1;
    }
    let s = to_valid_utf8(&lf);
    let mut b = Vec::with_capacity(s.len() + 256);
    b.extend_from_slice(b"<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<style>\n");
    b.extend_from_slice(b"pre { white-space: pre-wrap; margin: 32px; font-size: 12px; }\n");
    b.extend_from_slice(b"</style>\n</head>\n<body><pre>");
    escape_into(&mut b, &s);
    b.extend_from_slice(b"</pre></body>\n</html>\n");
    b
}

/// One line of CSV input at `pos`: up to and with the `\n`, with
/// `\r\n` as `\n`, and a `\r` at the end of the input dropped. `None` at the
/// end.
fn read_line<'a>(data: &'a [u8], pos: &mut usize) -> Option<std::borrow::Cow<'a, [u8]>> {
    let rest = &data[*pos..];
    if rest.is_empty() {
        return None;
    }
    let (mut line, at_eof) = match rest.iter().position(|&b| b == b'\n') {
        Some(i) => (&rest[..=i], false),
        None => (rest, true),
    };
    *pos += line.len();
    if at_eof && line.last() == Some(&b'\r') {
        line = &line[..line.len() - 1];
    }
    let n = line.len();
    if n >= 2 && line[n - 2] == b'\r' && line[n - 1] == b'\n' {
        let mut v = line[..n - 2].to_vec();
        v.push(b'\n');
        return Some(v.into());
    }
    Some(line.into())
}

fn length_nl(b: &[u8]) -> usize {
    usize::from(b.last() == Some(&b'\n'))
}

/// The rows of CSV text with `comma` as the separator (RFC 4180). The reader
/// is lax and has no error: a quote in an unquoted field, or a lone quote in
/// a quoted field, is kept as text. Empty lines are skipped. Rows can have
/// different counts of fields; [`rows_to_html`] pads them to the widest.
///
/// The read stops when the rows read have more than `max_fields` fields:
/// the padded table then has more cells than that too. The error is the
/// rows read and the widest of them.
pub(crate) fn parse_separated_values(
    data: &[u8],
    comma: u8,
    max_fields: usize,
) -> Result<Vec<Vec<Vec<u8>>>, (usize, usize)> {
    let data = data.strip_prefix(BOM).unwrap_or(data);
    let mut pos = 0;
    let mut rows = Vec::new();
    let mut fields_read = 0usize;
    'records: loop {
        let mut line = loop {
            match read_line(data, &mut pos) {
                None => break 'records,
                // An empty line is skipped.
                Some(l) if l.len() == length_nl(&l) => continue,
                Some(l) => break l.into_owned(),
            }
        };
        let mut fields: Vec<Vec<u8>> = Vec::new();
        'fields: loop {
            if line.first() != Some(&b'"') {
                match line.iter().position(|&b| b == comma) {
                    Some(i) => {
                        fields.push(line[..i].to_vec());
                        line.drain(..=i);
                        continue 'fields;
                    }
                    None => {
                        fields.push(line[..line.len() - length_nl(&line)].to_vec());
                        break 'fields;
                    }
                }
            }
            line.remove(0);
            let mut field = Vec::new();
            loop {
                if let Some(i) = line.iter().position(|&b| b == b'"') {
                    field.extend_from_slice(&line[..i]);
                    line.drain(..=i);
                    match line.first() {
                        Some(b'"') => {
                            field.push(b'"');
                            line.remove(0);
                        }
                        Some(&c) if c == comma => {
                            line.remove(0);
                            fields.push(field);
                            continue 'fields;
                        }
                        _ if length_nl(&line) == line.len() => {
                            fields.push(field);
                            break 'fields;
                        }
                        _ => field.push(b'"'),
                    }
                } else if !line.is_empty() {
                    field.extend_from_slice(&line);
                    line = read_line(data, &mut pos)
                        .map(|l| l.into_owned())
                        .unwrap_or_default();
                } else {
                    fields.push(field);
                    break 'fields;
                }
            }
        }
        fields_read = fields_read.saturating_add(fields.len());
        rows.push(fields);
        if fields_read > max_fields {
            return Err((rows.len(), rows_width(&rows)));
        }
    }
    Ok(rows)
}

/// The count of fields of the widest of `rows`.
pub(crate) fn rows_width(rows: &[Vec<Vec<u8>>]) -> usize {
    rows.iter().map(Vec::len).max().unwrap_or(0)
}

/// The fields of `row`, then empty fields up to `width`.
fn padded_row(row: &[Vec<u8>], width: usize) -> impl Iterator<Item = &[u8]> {
    let pad = width.saturating_sub(row.len());
    row.iter()
        .map(Vec::as_slice)
        .chain(std::iter::repeat_n(&[][..], pad))
}

/// An HTML document with a table with the first row as its head. Each row
/// is padded with empty cells to the widest ([`rows_width`]).
pub(crate) fn rows_to_html(rows: &[Vec<Vec<u8>>]) -> Vec<u8> {
    let width = rows_width(rows);
    let mut b = Vec::new();
    b.extend_from_slice(b"<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<style>\n");
    b.extend_from_slice(b"body { font-family: sans-serif; margin: 32px; }\n");
    b.extend_from_slice(b"table { border-collapse: collapse; }\n");
    b.extend_from_slice(b"th, td { border: 1px solid #d0d7de; padding: 6px 13px; }\n");
    b.extend_from_slice(b"</style>\n</head>\n<body>\n");
    if let Some((head, body)) = rows.split_first() {
        b.extend_from_slice(b"<table>\n<thead><tr>");
        for cell in padded_row(head, width) {
            b.extend_from_slice(b"<th>");
            escape_into(&mut b, cell);
            b.extend_from_slice(b"</th>");
        }
        b.extend_from_slice(b"</tr></thead>\n<tbody>\n");
        for row in body {
            b.extend_from_slice(b"<tr>");
            for cell in padded_row(row, width) {
                b.extend_from_slice(b"<td>");
                escape_into(&mut b, cell);
                b.extend_from_slice(b"</td>");
            }
            b.extend_from_slice(b"</tr>\n");
        }
        b.extend_from_slice(b"</tbody>\n</table>\n");
    }
    b.extend_from_slice(b"</body>\n</html>\n");
    b
}

pub(crate) fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The HTML of an image file: the format, the size, and a document of one
/// page of the image's pixel size.
pub(crate) fn image_html(data: &[u8]) -> Result<(Format, u32, u32, Vec<u8>), Error> {
    let cfg = decode_config(data).map_err(Repr::ImageConfig)?;
    let (format, mime) = match cfg.kind {
        "png" => (Format::Png, "image/png"),
        "jpeg" => (Format::Jpeg, "image/jpeg"),
        "heif" => (Format::Heic, "image/heic"),
        "webp" => {
            if is_animated_webp(data) {
                return Err(Repr::AnimatedWebp.into());
            }
            (Format::WebP, "image/webp")
        }
        kind => return Err(Repr::ImageFormat(kind).into()),
    };
    if cfg.width <= 0 || cfg.height <= 0 {
        return Err(Repr::ImageSize {
            width: cfg.width,
            height: cfg.height,
        }
        .into());
    }
    let (w, h) = (cfg.width, cfg.height);
    let mut sb = String::new();
    sb.push_str("<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<style>\n");
    sb.push_str("body { margin: 0 }\n");
    sb.push_str(&format!("@page {{ size: {w}px {h}px; margin: 0 }}\n"));
    sb.push_str("img { display: block }\n");
    sb.push_str("</style>\n</head>\n<body>\n");
    sb.push_str(&format!(
        "<img src=\"data:{mime};base64,{}\" width=\"{w}\" height=\"{h}\" alt=\"\">\n",
        base64(data)
    ));
    sb.push_str("</body>\n</html>\n");
    Ok((format, w as u32, h as u32, sb.into_bytes()))
}

/// Whether a WebP file is animated: a VP8X container with the animation flag.
fn is_animated_webp(data: &[u8]) -> bool {
    data.len() > 20
        && &data[0..4] == b"RIFF"
        && &data[8..12] == b"WEBP"
        && &data[12..16] == b"VP8X"
        && data[20] & 2 != 0
}

const SVGZ_MAX_SIZE: usize = 64 << 20;

/// The pages of an SVG file: one page of the SVG viewport size, with the scene as
/// its only item. A gzip stream (`.svgz`) is read first. `loader` reads the
/// `@import` rules of its `<style>` sheets; with `None` they are skipped.
pub(crate) fn svg_pages(
    data: &[u8],
    loader: Option<&dyn omnidoc_resource::ResourceLoader>,
) -> Result<Pages, Error> {
    let unzipped;
    let data = if data.starts_with(&[0x1f, 0x8b]) {
        unzipped = gzip::read_all(data, SVGZ_MAX_SIZE + 1).map_err(Repr::Svgz)?;
        if unzipped.len() > SVGZ_MAX_SIZE {
            return Err(Repr::SvgzTooLarge(SVGZ_MAX_SIZE).into());
        }
        &unzipped[..]
    } else {
        data
    };
    let imports =
        loader.map(|loader| move |sheet| omnidoc_layout_css::svg_style_imports(loader, sheet));
    let imports = imports.as_ref().map(|f| f as omnidoc_svg::ImportSheets<'_>);
    let scene = omnidoc_svg::scene::Scene::parse_with(data, None, imports).map_err(Repr::Svg)?;
    let (w, h) = (scene.width_pt, scene.height_pt);
    let renderer = omnidoc_svg_draw::Renderer::new(Arc::new(scene));
    Ok(Pages {
        pages: vec![Page {
            width_pt: w,
            height_pt: h,
            items: vec![Item::Vector(VectorItem {
                scene: Arc::new(renderer),
                x_pt: 0.0,
                y_pt: 0.0,
                w_pt: w,
                h_pt: h,
            })],
        }],
        canvas_background: Default::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_go() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foob"), "Zm9vYg==");
    }

    // The read stops at the row that takes the fields past the limit, so a
    // long input does not make field buffers past the budget.
    #[test]
    fn separated_values_stop_past_the_field_limit() {
        let data = b"a,b\n".repeat(1000);
        let rows = parse_separated_values(&data, b',', 10).map(|r| r.len());
        assert_eq!(rows, Err((6, 2)));
        let rows = parse_separated_values(&data, b',', 2000).map(|r| r.len());
        assert_eq!(rows, Ok(1000));
    }
}
