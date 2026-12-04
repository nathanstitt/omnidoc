//! Content-first format detection. Port of Go `detect.go`.

use omnidoc_cfb::File as Cfb;
use omnidoc_zip::Archive;

use crate::format::Format;
use crate::gzip;

/// Go `DetectFormat`: the format from the magic bytes, then from the
/// extension of `hint`, then from a sniff of SVG and HTML text.
pub fn detect_format(data: &[u8], hint: &str) -> Format {
    let f = detect_magic(data);
    if f != Format::Unknown {
        return f;
    }
    if is_other_compound_file(data) {
        return Format::Unknown;
    }
    let f = Format::from_path(hint);
    if f != Format::Unknown {
        return f;
    }
    if sniff_svg(data) {
        return Format::Svg;
    }
    if sniff_html(data) {
        return Format::Html;
    }
    Format::Unknown
}

const PDF_HEADER_WINDOW: usize = 1024;

fn detect_magic(data: &[u8]) -> Format {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Format::Png;
    }
    if data.starts_with(b"\xFF\xD8\xFF") {
        return Format::Jpeg;
    }
    if data.starts_with(b"PK\x03\x04") || data.starts_with(b"PK\x05\x06") {
        return classify_opc(data);
    }
    if data.starts_with(b"{\\rtf") {
        return Format::Rtf;
    }
    if is_xls(data) {
        return Format::Xls;
    }
    if data.starts_with(&[0x1f, 0x8b]) {
        return detect_gzip(data);
    }
    if is_riff_webp(data) {
        return Format::WebP;
    }
    let f = classify_isobmff(data);
    if f != Format::Unknown {
        return f;
    }
    let window = &data[..data.len().min(PDF_HEADER_WINDOW)];
    if window.windows(5).any(|w| w == b"%PDF-") {
        return Format::Pdf;
    }
    Format::Unknown
}

/// Go `xls.IsXLS`: a compound file with a workbook stream.
fn is_xls(data: &[u8]) -> bool {
    Cfb::open(data).is_ok_and(|f| f.has_stream(&["Workbook"]) || f.has_stream(&["Book"]))
}

/// A compound file that is not a workbook (a legacy Word or PowerPoint
/// file): the extension must not claim it.
fn is_other_compound_file(data: &[u8]) -> bool {
    if !omnidoc_cfb::is_cfb(data) {
        return false;
    }
    Cfb::open(data).is_ok_and(|f| !f.has_stream(&["Workbook"]) && !f.has_stream(&["Book"]))
}

fn is_riff_webp(data: &[u8]) -> bool {
    data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP"
}

fn detect_gzip(data: &[u8]) -> Format {
    match gzip::prefix(data, 4096) {
        Some(prefix) if sniff_svg(&prefix) => Format::Svg,
        _ => Format::Unknown,
    }
}

fn is_heif_brand(b: &[u8]) -> bool {
    matches!(
        b,
        b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" | b"hevm" | b"hevs"
    )
}

fn classify_isobmff(data: &[u8]) -> Format {
    if data.len() < 12 || &data[4..8] != b"ftyp" {
        return Format::Unknown;
    }
    let size = u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
    if size < 16 || size > data.len() {
        return Format::Unknown;
    }
    if is_heif_brand(&data[8..12]) {
        return Format::Heic;
    }
    if &data[8..12] == b"mif1" {
        let mut off = 16;
        while off + 4 <= size {
            if is_heif_brand(&data[off..off + 4]) {
                return Format::Heic;
            }
            off += 4;
        }
    }
    Format::Unknown
}

/// DOCX, XLSX, PPTX or EPUB from the part names of a zip.
fn classify_opc(data: &[u8]) -> Format {
    let Ok(archive) = Archive::new(data) else {
        return Format::Unknown;
    };
    let (mut content_types, mut word, mut xl, mut ppt) = (false, false, false, false);
    for f in &archive.files {
        let name = f.name.as_slice();
        match name {
            b"word/document.xml" => return Format::Docx,
            b"xl/workbook.xml" => return Format::Xlsx,
            b"ppt/presentation.xml" => return Format::Pptx,
            b"mimetype" => {
                let mt = match archive.read_partial(f, 64) {
                    Ok(b) | Err((b, _)) => b,
                };
                if trim_go_space(&mt) == b"application/epub+zip" {
                    return Format::Epub;
                }
            }
            b"[Content_Types].xml" => content_types = true,
            n if n.starts_with(b"word/") => word = true,
            n if n.starts_with(b"xl/") => xl = true,
            n if n.starts_with(b"ppt/") => ppt = true,
            _ => {}
        }
    }
    match (content_types, word, xl, ppt) {
        (true, true, _, _) => Format::Docx,
        (true, _, true, _) => Format::Xlsx,
        (true, _, _, true) => Format::Pptx,
        _ => Format::Unknown,
    }
}

/// Go `strings.TrimSpace` on bytes: ASCII space, and the Unicode spaces of
/// valid UTF-8.
fn trim_go_space(b: &[u8]) -> &[u8] {
    match std::str::from_utf8(b) {
        Ok(s) => s
            .trim_matches(|c: char| c.is_whitespace() || c == '\u{85}')
            .as_bytes(),
        Err(_) => b.trim_ascii(),
    }
}

const HTML_SNIFF_PATTERNS: [&[u8]; 16] = [
    b"<!DOCTYPE HTML",
    b"<HTML",
    b"<HEAD",
    b"<SCRIPT",
    b"<IFRAME",
    b"<H1",
    b"<DIV",
    b"<FONT",
    b"<TABLE",
    b"<A",
    b"<STYLE",
    b"<TITLE",
    b"<B",
    b"<BODY",
    b"<BR",
    b"<P",
];

fn is_sniff_space(c: u8) -> bool {
    matches!(c, b'\t' | b'\n' | b'\x0c' | b'\r' | b' ')
}

fn trim_sniff_space(data: &[u8]) -> &[u8] {
    let n = data.iter().take_while(|&&c| is_sniff_space(c)).count();
    &data[n..]
}

fn find(data: &[u8], pat: &[u8]) -> Option<usize> {
    data.windows(pat.len()).position(|w| w == pat)
}

/// An SVG root element after the prolog (declarations, comments, a
/// doctype).
fn sniff_svg(data: &[u8]) -> bool {
    let mut data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    loop {
        data = trim_sniff_space(data);
        if data.starts_with(b"<?") {
            let Some(i) = find(data, b"?>") else {
                return false;
            };
            data = &data[i + 2..];
        } else if data.starts_with(b"<!--") {
            let Some(i) = find(data, b"-->") else {
                return false;
            };
            data = &data[i + 3..];
        } else if data.starts_with(b"<!") {
            let Some(i) = data.iter().position(|&c| c == b'>') else {
                return false;
            };
            data = &data[i + 1..];
        } else {
            if data.len() < 5 || !data[..4].eq_ignore_ascii_case(b"<svg") {
                return false;
            }
            return match data[4] {
                b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'>' | b'/' => true,
                b':' => {
                    let rest = &data[5..];
                    rest.len() > 3
                        && rest[..3].eq_ignore_ascii_case(b"svg")
                        && matches!(
                            rest[3],
                            b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'>' | b'/'
                        )
                }
                _ => false,
            };
        }
    }
}

/// The HTML signatures of the WHATWG MIME sniffing standard, and a leading
/// comment or XML declaration.
fn sniff_html(data: &[u8]) -> bool {
    let data = trim_sniff_space(data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data));
    if data.starts_with(b"<!--") {
        return true;
    }
    if data.len() >= 5 && data[..5].eq_ignore_ascii_case(b"<?xml") {
        return true;
    }
    HTML_SNIFF_PATTERNS.iter().any(|pat| {
        data.len() > pat.len()
            && data[..pat.len()].eq_ignore_ascii_case(pat)
            && matches!(
                data[pat.len()],
                b' ' | b'\t' | b'\n' | b'\x0c' | b'\r' | b'>'
            )
    })
}
