//! Content-first format detection.

use omnidoc_cfb::File as Cfb;
use omnidoc_xml::decoder::Decoder;
use omnidoc_xml::dom::Token;
use omnidoc_zip::Archive;

use crate::format::Format;
use crate::gzip;

/// The format from the magic bytes, then from the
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
    if omnidoc_xls::is_xls(data) {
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
    let Some(&[s0, s1, s2, s3, ..]) = data.first_chunk::<12>() else {
        return Format::Unknown;
    };
    if &data[4..8] != b"ftyp" {
        return Format::Unknown;
    }
    let size = u32::from_be_bytes([s0, s1, s2, s3]) as usize;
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

/// The most bytes of the ODF manifest that the fallback reads.
const MAX_MANIFEST_SIZE: u64 = 1 << 20;

/// The format of an ODF media type. Only the exact types count: unlike
/// `Format::from_mime`, an unknown `text/*` type is not plain text here.
fn odf_format(media_type: &str) -> Format {
    match media_type {
        "application/vnd.oasis.opendocument.text"
        | "application/vnd.oasis.opendocument.text-template" => Format::Odt,
        "application/vnd.oasis.opendocument.spreadsheet"
        | "application/vnd.oasis.opendocument.spreadsheet-template" => Format::Ods,
        "application/vnd.oasis.opendocument.presentation"
        | "application/vnd.oasis.opendocument.presentation-template" => Format::Odp,
        _ => Format::Unknown,
    }
}

/// The ODF format that the root entry of `META-INF/manifest.xml` names.
/// A file with no `mimetype` entry has only this. Any read or parse error
/// gives `Unknown`.
fn odf_from_manifest(archive: &Archive, manifest: &omnidoc_zip::File) -> Format {
    let Ok(bytes) = archive.read(manifest, MAX_MANIFEST_SIZE) else {
        return Format::Unknown;
    };
    let mut dec = Decoder::new(&bytes);
    while let Ok(Some(token)) = dec.token() {
        let Token::Start { local, attrs, .. } = token else {
            continue;
        };
        if local != "file-entry" {
            continue;
        }
        let attr = |key: &str| {
            attrs
                .iter()
                .find(|a| a.key == key)
                .map(|a| a.value.as_str())
        };
        if attr("full-path") == Some("/") {
            return odf_format(attr("media-type").unwrap_or("").trim());
        }
    }
    Format::Unknown
}

/// DOCX, XLSX, PPTX, EPUB, ODT, ODS or ODP from the part names of a zip.
fn classify_opc(data: &[u8]) -> Format {
    let Ok(archive) = Archive::new(data) else {
        return Format::Unknown;
    };
    let (mut content_types, mut word, mut xl, mut ppt) = (false, false, false, false);
    // An ODF type is only a candidate until the whole list is read: the part
    // names of an OPC file win.
    let mut odf = None;
    let (mut content_xml, mut manifest) = (false, None);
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
                let mt = trim_space_bytes(&mt);
                if mt == b"application/epub+zip" {
                    return Format::Epub;
                }
                odf = Some(std::str::from_utf8(mt).map_or(Format::Unknown, odf_format));
            }
            b"content.xml" => content_xml = true,
            b"META-INF/manifest.xml" => manifest = Some(f),
            b"[Content_Types].xml" => content_types = true,
            n if n.starts_with(b"word/") => word = true,
            n if n.starts_with(b"xl/") => xl = true,
            n if n.starts_with(b"ppt/") => ppt = true,
            _ => {}
        }
    }
    match (content_types, word, xl, ppt) {
        (true, true, _, _) => return Format::Docx,
        (true, _, true, _) => return Format::Xlsx,
        (true, _, _, true) => return Format::Pptx,
        _ => {}
    }
    match (odf, manifest) {
        // A `mimetype` entry is final, also when it is not an ODF type.
        (Some(format), _) => format,
        (None, Some(manifest)) if content_xml => odf_from_manifest(&archive, manifest),
        _ => Format::Unknown,
    }
}

/// `b` with leading and trailing white space removed: the Unicode white
/// space of valid UTF-8, else ASCII white space.
fn trim_space_bytes(b: &[u8]) -> &[u8] {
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

#[cfg(test)]
mod tests {
    use super::*;
    use omnidoc_zip::{dos_time, Writer};

    const TEXT: &str = "application/vnd.oasis.opendocument.text";
    const SHEET: &str = "application/vnd.oasis.opendocument.spreadsheet";
    const GRAPHICS: &str = "application/vnd.oasis.opendocument.graphics";

    fn zip(entries: &[(&str, &str)]) -> Vec<u8> {
        let (time, date) = dos_time(2026, 12, 17, 0, 0, 0);
        let mut w = Writer::new();
        for (name, body) in entries {
            w.add_stored(name.as_bytes(), body.as_bytes(), time, date)
                .expect("add entry");
        }
        w.finish().expect("finish zip")
    }

    fn manifest(root_type: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
             <manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\">\
             <manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/>\
             <manifest:file-entry manifest:full-path=\"/\" manifest:media-type=\"{root_type}\"/>\
             </manifest:manifest>"
        )
    }

    #[test]
    fn odf_is_detected_from_mimetype_and_manifest() {
        let by_mimetype = zip(&[("mimetype", TEXT), ("content.xml", "<a/>")]);
        assert_eq!(detect_format(&by_mimetype, ""), Format::Odt);

        let by_manifest = zip(&[
            ("content.xml", "<a/>"),
            ("META-INF/manifest.xml", &manifest(SHEET)),
        ]);
        assert_eq!(detect_format(&by_manifest, ""), Format::Ods);

        let graphics = zip(&[("mimetype", GRAPHICS), ("content.xml", "<a/>")]);
        assert_eq!(detect_format(&graphics, ""), Format::Unknown);

        // A manifest of another type than the three read ones is not read.
        let graphics_manifest = zip(&[
            ("content.xml", "<a/>"),
            ("META-INF/manifest.xml", &manifest(GRAPHICS)),
        ]);
        assert_eq!(detect_format(&graphics_manifest, ""), Format::Unknown);

        // A `mimetype` entry is final: the manifest does not override it.
        let conflict = zip(&[
            ("mimetype", GRAPHICS),
            ("content.xml", "<a/>"),
            ("META-INF/manifest.xml", &manifest(TEXT)),
        ]);
        assert_eq!(detect_format(&conflict, ""), Format::Unknown);
    }

    /// A template has the body of its document type, in the `mimetype`
    /// entry and in the manifest.
    #[test]
    fn odf_templates_are_their_document_type() {
        for (template, format) in [
            ("text-template", Format::Odt),
            ("spreadsheet-template", Format::Ods),
            ("presentation-template", Format::Odp),
        ] {
            let mt = format!("application/vnd.oasis.opendocument.{template}");
            let by_mimetype = zip(&[("mimetype", &mt), ("content.xml", "<a/>")]);
            assert_eq!(detect_format(&by_mimetype, ""), format, "{template}");
            let by_manifest = zip(&[
                ("content.xml", "<a/>"),
                ("META-INF/manifest.xml", &manifest(&mt)),
            ]);
            assert_eq!(detect_format(&by_manifest, ""), format, "{template}");
        }
    }

    /// White space around the media type of the manifest root entry is
    /// not part of the type.
    #[test]
    fn a_padded_manifest_media_type_is_trimmed() {
        let padded = zip(&[
            ("content.xml", "<a/>"),
            ("META-INF/manifest.xml", &manifest(&format!(" \t{TEXT} \n"))),
        ]);
        assert_eq!(detect_format(&padded, ""), Format::Odt);
    }

    #[test]
    fn docx_stays_docx() {
        for mimetype in ["application/x-other", TEXT] {
            let docx = zip(&[
                ("mimetype", mimetype),
                ("[Content_Types].xml", "<Types/>"),
                ("word/document.xml", "<w:document/>"),
            ]);
            assert_eq!(detect_format(&docx, ""), Format::Docx, "{mimetype}");
        }
    }
}
