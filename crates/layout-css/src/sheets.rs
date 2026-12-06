//! The author stylesheets of a document: the `<style>` sheets, the linked
//! sheets, and the sheets that they import (CSS Cascade 4 §2.1).

use omnidoc_css::{Media, Origin, OriginSheet, Stylesheet};
use omnidoc_resource::ResourceLoader;

/// The most levels of `@import` that are read; a deeper import is skipped.
const MAX_IMPORT_DEPTH: usize = 16;

/// Adds a sheet to `out`, after the sheets that it imports. `url` is the
/// URL of the sheet, `None` for a `<style>` sheet: its URLs are relative to
/// the document. `chain` has the URLs of the sheets that import this one.
pub(crate) fn add_author_sheet(
    out: &mut Vec<OriginSheet>,
    mut sheet: Stylesheet,
    url: Option<&str>,
    media: Media,
    loader: Option<&dyn ResourceLoader>,
    chain: &mut Vec<String>,
) {
    if let Some(base) = url {
        sheet.map_urls(&|reference| resolve_against(base, reference));
    }
    for import in std::mem::take(&mut sheet.imports) {
        let Some(loader) = loader else { break };
        if chain.len() >= MAX_IMPORT_DEPTH {
            tracing::warn!(
                "css: @import {:?}: more than {MAX_IMPORT_DEPTH} levels of @import (skipped)",
                import.url
            );
            continue;
        }
        if chain.contains(&import.url) {
            tracing::warn!(
                "css: @import {:?}: the sheet imports itself (skipped)",
                import.url
            );
            continue;
        }
        let data = match loader.load(&import.url) {
            Ok(resource) => resource.data,
            Err(e) => {
                tracing::warn!(
                    "css: @import {:?}: {} (skipped)",
                    import.url,
                    omnidoc_render::ErrorChain(&e)
                );
                continue;
            }
        };
        let inner = Stylesheet::parse(&String::from_utf8_lossy(&data));
        let inner_media = if import.media == Media::All {
            media
        } else {
            import.media
        };
        chain.push(import.url.clone());
        add_author_sheet(
            out,
            inner,
            Some(&import.url),
            inner_media,
            Some(loader),
            chain,
        );
        chain.pop();
    }
    if media != Media::All {
        // A rule for another media type than the sheet applies to neither.
        sheet
            .rules
            .retain(|r| r.media == Media::All || r.media == media);
        for r in sheet.rules.iter_mut() {
            r.media = media;
        }
    }
    out.push(OriginSheet {
        sheet,
        origin: Origin::Author,
    });
}

/// A `<style>` sheet of an SVG document with the sheets that it imports,
/// in cascade order: the [`omnidoc_svg::ImportSheets`] of an SVG document
/// whose URLs are relative to the loader (an inline `<svg>`, or an SVG
/// file opened on its own).
pub fn svg_style_imports(loader: &dyn ResourceLoader, sheet: Stylesheet) -> Vec<Stylesheet> {
    let mut out = Vec::new();
    add_author_sheet(
        &mut out,
        sheet,
        None,
        Media::All,
        Some(loader),
        &mut Vec::new(),
    );
    out.into_iter().map(|s| s.sheet).collect()
}

/// `reference` resolved against the URL `base` of a stylesheet (CSS Values
/// 4 §4.5.1). An absolute reference, a fragment (`#id`, in the document)
/// and a path from the root stay as they are. A relative `base` is relative
/// to the document, and so is the result.
pub(crate) fn resolve_against(base: &str, reference: &str) -> String {
    let reference_t = reference.trim();
    if reference_t.is_empty() || reference_t.starts_with('#') || has_scheme(reference_t) {
        return reference.to_string();
    }
    if has_scheme(base) {
        let parsed = omnidoc_resource::url::parse(base)
            .ok()
            .filter(|b| b.opaque.is_empty())
            .zip(omnidoc_resource::url::parse(reference_t).ok());
        return match parsed {
            Some((b, r)) => b.resolve_reference(&r).to_string(),
            // A `data:` sheet is no base.
            None => reference.to_string(),
        };
    }
    if reference_t.starts_with('/') {
        return reference.to_string();
    }
    let base_path = base.split(['?', '#']).next().unwrap_or_default();
    let dir = base_path.rfind('/').map_or("", |i| &base_path[..=i]);
    let split = reference_t.find(['?', '#']).unwrap_or(reference_t.len());
    let (path, rest) = reference_t.split_at(split);
    format!("{}{rest}", remove_dot_segments(&format!("{dir}{path}")))
}

/// RFC 3986 §3.1: `scheme ":"`, a letter and then letters, digits, `+`,
/// `-` and `.`.
fn has_scheme(s: &str) -> bool {
    let Some(colon) = s.find(':') else {
        return false;
    };
    let scheme = &s[..colon];
    scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// A relative path with `.` and `..` segments removed; a `..` that goes
/// above the start stays.
fn remove_dot_segments(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let segments: Vec<&str> = path.split('/').collect();
    let last = segments.len() - 1;
    for (i, seg) in segments.into_iter().enumerate() {
        match seg {
            "." => {}
            ".." if out.last().is_some_and(|s| *s != "..") => {
                out.pop();
            }
            _ => out.push(seg),
        }
        // A path that ends with `.` or `..` names a directory.
        if i == last && matches!(seg, "." | "..") && out.last() != Some(&"..") {
            out.push("");
        }
    }
    out.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_against_a_sheet() {
        let r = resolve_against;
        assert_eq!(r("css/a.css", "img/b.png"), "css/img/b.png");
        assert_eq!(r("css/a.css", "../b.png"), "b.png");
        assert_eq!(r("css/a.css", "../../b.png?x#y"), "../b.png?x#y");
        assert_eq!(r("a.css", "./b.png"), "b.png");
        assert_eq!(r("css/a.css?v=1", "b.png"), "css/b.png");
        assert_eq!(r("css/a.css", "#f"), "#f");
        assert_eq!(
            r("css/a.css", "data:image/png;base64,AA"),
            "data:image/png;base64,AA"
        );
        assert_eq!(r("css/a.css", "/b.png"), "/b.png");
        assert_eq!(r("http://h/css/a.css", "../b.png"), "http://h/b.png");
        assert_eq!(r("data:text/css,p{}", "b.png"), "b.png");
    }
}
