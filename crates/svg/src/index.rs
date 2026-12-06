//! The data of the whole document that the scene builder needs before it
//! starts: the author stylesheets and the id tables.

use std::collections::HashMap;

use omnidoc_css::Stylesheet;

use crate::doc::{Document, ElId};

/// See the module documentation.
#[derive(Debug, Default)]
pub struct DocIndex {
    /// The author stylesheets in document order.
    pub sheets: Vec<Stylesheet>,
    /// The first SVG element in document order for each id.
    pub ids: HashMap<String, ElId>,
    /// The entries of `ids` whose element is in a `<defs>`.
    pub defs: HashMap<String, ElId>,
}

impl DocIndex {
    /// Reads the document. The walk goes into `<defs>` and into each
    /// element, because a `<style>` in a hidden subtree applies to all the
    /// document.
    ///
    /// `warn` gets a key and a message for each problem, each time; the
    /// caller drops the repeats of a key.
    pub fn build(doc: &Document, warn: &mut dyn FnMut(&str, String)) -> DocIndex {
        DocIndex::build_with_imports(doc, None, warn)
    }

    /// As [`DocIndex::build`]; `imports` reads the `@import` rules of the
    /// `<style>` sheets. With `None` they are skipped with a warning.
    pub fn build_with_imports(
        doc: &Document,
        imports: Option<ImportSheets<'_>>,
        warn: &mut dyn FnMut(&str, String),
    ) -> DocIndex {
        let mut idx = DocIndex::default();
        if doc.elements.is_empty() {
            return idx;
        }
        // The elements are in document order, and a parent is before its
        // children, so one pass gives the result of a pre-order walk.
        let mut in_defs = vec![false; doc.elements.len()];
        for (id, el) in doc.elements.iter().enumerate() {
            if let Some(parent) = el.parent {
                let p = doc.el(parent);
                in_defs[id] = in_defs[parent] || (p.is_svg() && p.local == "defs");
            }
            if !el.is_svg() {
                continue;
            }
            if !el.id.is_empty() {
                idx.record_id(doc, id, in_defs[id], warn);
            }
            if el.local == "style" {
                idx.add_sheet(doc, id, imports, warn);
            }
        }
        idx
    }

    fn record_id(
        &mut self,
        doc: &Document,
        id: ElId,
        in_defs: bool,
        warn: &mut dyn FnMut(&str, String),
    ) {
        let name = &doc.el(id).id;
        if self.ids.contains_key(name) {
            warn(
                &format!("svg-dup-id-{name}"),
                format!("svg: duplicate id {name:?}, using first occurrence"),
            );
            return;
        }
        self.ids.insert(name.clone(), id);
        if in_defs {
            self.defs.insert(name.clone(), id);
        }
    }

    fn add_sheet(
        &mut self,
        doc: &Document,
        id: ElId,
        imports: Option<ImportSheets<'_>>,
        warn: &mut dyn FnMut(&str, String),
    ) {
        let el = doc.el(id);
        let ty = el.attr("type").unwrap_or_default();
        if !is_css_type(ty) {
            warn(
                "svg-style-type",
                format!("svg: <style type={ty:?}> is not text/css (skipped)"),
            );
            return;
        }
        let src = &el.text;
        if src.trim().is_empty() {
            return;
        }
        let sheet = Stylesheet::parse(src);
        let sheets = match imports {
            Some(imports) => imports(sheet),
            None => {
                if !sheet.imports.is_empty() {
                    warn(
                        "svg-style-import",
                        "svg: <style> @import is not read (an SVG image, or no resource loader; skipped)"
                            .to_string(),
                    );
                }
                vec![sheet]
            }
        };
        for sheet in sheets {
            for u in &sheet.unsupported {
                warn(
                    &format!("svg-selector:{}", u.construct),
                    format!(
                        "svg: <style> {} is not supported; rules using it are ignored (first: {:?})",
                        u.construct, u.selector
                    ),
                );
            }
            self.sheets.push(sheet);
        }
    }
}

/// Reads the `@import` rules of a `<style>` sheet (CSS Cascade 4 §2.1): the
/// sheets that it imports, each after the sheets that it imports in turn,
/// then the sheet itself. The host gives it: it knows the URL of the
/// document and how to load a file.
pub type ImportSheets<'a> = &'a dyn Fn(Stylesheet) -> Vec<Stylesheet>;

/// True if the `type` of a `<style>` is CSS: empty, or `text/css` with no
/// regard to ASCII case and to parameters (`;charset=...`).
fn is_css_type(t: &str) -> bool {
    if t.is_empty() {
        return true;
    }
    let t = t.split(';').next().unwrap_or_default();
    t.trim().eq_ignore_ascii_case("text/css")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(src: &str) -> (Document, DocIndex, Vec<String>) {
        let doc = Document::parse(src.as_bytes()).unwrap();
        let mut keys = Vec::new();
        let idx = DocIndex::build(&doc, &mut |k, _| keys.push(k.to_string()));
        (doc, idx, keys)
    }

    #[test]
    fn first_id_wins_and_defs_agrees() {
        let (doc, idx, keys) = build(
            r#"<svg xmlns="http://www.w3.org/2000/svg" id="r">
                <rect id="a"/>
                <defs id="d"><rect id="a"/><g><rect id="b"/></g></defs>
                <x:rect xmlns:x="urn:x" id="c"/>
            </svg>"#,
        );
        assert_eq!(doc.el(idx.ids["a"]).parent, Some(Document::ROOT));
        assert!(!idx.defs.contains_key("a"));
        assert!(!idx.defs.contains_key("d"));
        assert!(idx.defs.contains_key("b"));
        assert!(!idx.ids.contains_key("c"));
        assert_eq!(keys, ["svg-dup-id-a"]);
    }

    #[test]
    fn style_elements() {
        let (_, idx, keys) = build(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                <style type="Text/CSS; charset=utf-8">rect { fill: red }</style>
                <style type="text/nonsense">rect { fill: blue }</style>
                <style>   </style>
                <style>@IMPORT url(a.css); circle { fill: red }</style>
            </svg>"#,
        );
        assert_eq!(idx.sheets.len(), 2);
        assert_eq!(idx.sheets[0].rules.len(), 1);
        assert_eq!(keys, ["svg-style-type", "svg-style-import"]);
    }

    // A MIME type and a CSS at-rule name are ASCII case-insensitive (RFC
    // 2045 §5.1, CSS Syntax 3 §2.1): `ſ` (U+017F) is not `s`, and `İ`
    // (U+0130) is not `i`.
    #[test]
    fn style_type_and_import_are_ascii_case_insensitive() {
        assert!(is_css_type("TEXT/Css ; charset=utf-8"));
        assert!(!is_css_type("text/c\u{17F}s"));
        assert_eq!(Stylesheet::parse("@ImPoRt url(a.css);").imports.len(), 1);
        assert!(Stylesheet::parse("@\u{130}mport url(a.css);")
            .imports
            .is_empty());
    }
}
