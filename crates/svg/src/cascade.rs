//! The SVG cascade: presentation attributes, then the rules of the author
//! stylesheets, then the `style` attribute. Port of Go `cascade.go` and
//! `hints.go`.

use std::collections::{BTreeMap, HashMap};

use omnidoc_css::{parse_declarations, Media, Node, Selector, SiblingIndex, Specificity};
use omnidoc_render::Rgba8;

use crate::doc::{Document, ElId};
use crate::index::DocIndex;

/// The specificity of an `!important` declaration of a `style` attribute:
/// above each selector.
const INLINE_IMPORTANT_IDS: i64 = 1 << 20;

/// The attributes that are style properties (SVG 2, "Presentation
/// attributes"), in the order of Go.
pub const PRESENTATION_ATTRS: [&str; 49] = [
    "color",
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-opacity",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "opacity",
    "display",
    "visibility",
    "stop-color",
    "stop-opacity",
    "clip-path",
    "clip-rule",
    "mask",
    "mask-type",
    "filter",
    "flood-color",
    "flood-opacity",
    "color-interpolation-filters",
    "overflow",
    "marker-start",
    "marker-mid",
    "marker-end",
    "font",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "font-stretch",
    "font-variant",
    "kerning",
    "font-kerning",
    "writing-mode",
    "text-orientation",
    "text-anchor",
    "direction",
    "unicode-bidi",
    "letter-spacing",
    "word-spacing",
    "dominant-baseline",
    "alignment-baseline",
    "baseline-shift",
    "text-decoration",
];

/// An ancestor of an inline `<svg>` in its host document, as a selector
/// sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostElement {
    pub tag: String,
    pub id: String,
    pub classes: Vec<String>,
    pub attrs: BTreeMap<String, String>,
    pub sibling: Option<SiblingIndex>,
}

/// The data of the host document of an inline `<svg>`. Go has a `css.Node`
/// for the parent; here the ancestors are a list, so the SVG code does not
/// depend on the type of the host tree.
#[derive(Debug, Clone, Default)]
pub struct HostContext {
    /// The stylesheets of the host. They are before the sheets of the SVG
    /// in source order.
    pub sheets: Vec<omnidoc_css::Stylesheet>,
    /// The `color` that the `<svg>` inherits. Alpha 0: not given.
    pub color: Rgba8,
    /// The font size that the `<svg>` inherits, in points. 0: not given.
    pub font_size_pt: f64,
    /// The font family that the `<svg>` inherits. Empty: not given.
    pub font_family: String,
    /// The ancestors of the `<svg>` element, the parent first.
    pub ancestors: Vec<HostElement>,
}

impl HostContext {
    /// True if the context gives nothing.
    pub fn is_empty(&self) -> bool {
        self.sheets.is_empty()
            && self.color.a == 0
            && self.font_size_pt == 0.0
            && self.font_family.is_empty()
            && self.ancestors.is_empty()
    }
}

/// An element as a selector sees it: an element of the SVG document, or an
/// ancestor in the host document. The names are compared as written: SVG
/// names have upper-case letters (`linearGradient`, `viewBox`).
#[derive(Debug, Clone, Copy)]
pub enum CssNode<'a> {
    Svg {
        doc: &'a Document,
        id: ElId,
        host: &'a [HostElement],
    },
    /// `chain[0]` is the element; its parent is `chain[1]`.
    Host { chain: &'a [HostElement] },
}

impl<'a> CssNode<'a> {
    pub fn new(doc: &'a Document, id: ElId, host: &'a [HostElement]) -> CssNode<'a> {
        CssNode::Svg { doc, id, host }
    }
}

impl<'a> Node<'a> for CssNode<'a> {
    fn tag(&self) -> &'a str {
        match *self {
            CssNode::Svg { doc, id, .. } => &doc.elements[id].local,
            CssNode::Host { chain } => &chain[0].tag,
        }
    }

    fn id(&self) -> &'a str {
        match *self {
            CssNode::Svg { doc, id, .. } => &doc.elements[id].id,
            CssNode::Host { chain } => &chain[0].id,
        }
    }

    fn classes(&self) -> &'a [String] {
        match *self {
            CssNode::Svg { doc, id, .. } => &doc.elements[id].classes,
            CssNode::Host { chain } => &chain[0].classes,
        }
    }

    fn parent(&self) -> Option<Self> {
        let chain = match *self {
            CssNode::Svg { doc, id, host } => match doc.elements[id].parent {
                Some(parent) => {
                    return Some(CssNode::Svg {
                        doc,
                        id: parent,
                        host,
                    })
                }
                // At the root the chain continues in the host document.
                None => host,
            },
            CssNode::Host { chain } => &chain[1..],
        };
        (!chain.is_empty()).then_some(CssNode::Host { chain })
    }

    fn attr(&self, key: &str) -> Option<&'a str> {
        match *self {
            CssNode::Svg { doc, id, .. } => doc.elements[id].attr(key),
            CssNode::Host { chain } => chain[0].attrs.get(key).map(String::as_str),
        }
    }

    fn prev_sibling(&self) -> Option<Self> {
        // An element of the host document has no siblings here.
        let CssNode::Svg { doc, id, host } = *self else {
            return None;
        };
        let kids = &doc.elements[doc.elements[id].parent?].kids;
        let i = kids.iter().position(|&k| k == id)?;
        let prev = *kids.get(i.checked_sub(1)?)?;
        Some(CssNode::Svg {
            doc,
            id: prev,
            host,
        })
    }

    fn sibling_index(&self) -> Option<SiblingIndex> {
        match *self {
            // Go gives no structural position for an SVG element.
            CssNode::Svg { .. } => None,
            CssNode::Host { chain } => chain[0].sibling,
        }
    }
}

/// The winning value of each property of one element.
#[derive(Debug, Clone, Default)]
pub struct Resolved(HashMap<String, String>);

impl Resolved {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    /// Records a declaration. The `marker` shorthand writes its three
    /// longhands at this time, so that a shorthand and a longhand compete
    /// in the order of the cascade.
    fn set(&mut self, prop: &str, val: &str) {
        self.0.insert(prop.to_string(), val.to_string());
        if prop == "marker" {
            for longhand in ["marker-start", "marker-mid", "marker-end"] {
                self.0.insert(longhand.to_string(), val.to_string());
            }
        }
    }
}

/// The style inputs of one document.
#[derive(Clone, Copy)]
pub struct CascadeCtx<'a> {
    pub doc: &'a Document,
    /// With `None`, only the presentation attributes apply.
    pub idx: Option<&'a DocIndex>,
    pub host: Option<&'a HostContext>,
}

struct Matched<'a> {
    prop: &'a str,
    value: &'a str,
    inline: bool,
    spec: Specificity,
    order: usize,
}

impl<'a> CascadeCtx<'a> {
    /// The host context, if it gives something.
    pub fn host_context(&self) -> Option<&'a HostContext> {
        self.host.filter(|h| !h.is_empty())
    }

    /// Computes the winning value of each property of an element.
    pub fn resolve(&self, id: ElId) -> Resolved {
        let el = self.doc.el(id);
        let mut resolved = Resolved::default();
        // Presentation attributes: specificity zero, never important.
        for name in PRESENTATION_ATTRS {
            if let Some(v) = el.attr(name) {
                resolved.set(name, v);
            }
        }
        let Some(idx) = self.idx else {
            return resolved;
        };

        let (mut normal, mut important): (Vec<Matched>, Vec<Matched>) = (Vec::new(), Vec::new());
        let mut order = 0;
        let host_chain: &[HostElement] = self.host_context().map_or(&[], |h| &h.ancestors);
        let node = CssNode::new(self.doc, id, host_chain);
        // The host sheets are first: at equal specificity a rule of the SVG
        // wins.
        let host_sheets = self.host.map_or(&[][..], |h| &h.sheets);
        for sheet in host_sheets.iter().chain(&idx.sheets) {
            for rule in &sheet.rules {
                // The media type is screen: an SVG has no print path yet.
                if rule.media != Media::All && rule.media != Media::Screen {
                    continue;
                }
                if rule.selectors.is_empty() {
                    tracing::warn!("svg: a style rule matched no selectors (skipped)");
                    continue;
                }
                let Some(spec) = best_match(&rule.selectors, node) else {
                    order += rule.declarations.len();
                    continue;
                };
                for d in &rule.declarations {
                    let m = Matched {
                        prop: &d.property,
                        value: &d.value,
                        inline: false,
                        spec,
                        order,
                    };
                    if d.important {
                        important.push(m);
                    } else {
                        normal.push(m);
                    }
                    order += 1;
                }
            }
        }

        // 1. Normal declarations of the sheets, by specificity and then by
        //    source order.
        normal.sort_by_key(|m| (m.spec, m.order));
        for m in &normal {
            resolved.set(m.prop, m.value);
        }

        // 2. Normal declarations of the `style` attribute.
        let inline = el.attr("style").map(parse_declarations).unwrap_or_default();
        for d in &inline {
            if d.important {
                important.push(Matched {
                    prop: &d.property,
                    value: &d.value,
                    inline: true,
                    spec: Specificity {
                        ids: INLINE_IMPORTANT_IDS,
                        ..Default::default()
                    },
                    order,
                });
                order += 1;
            } else {
                resolved.set(&d.property, &d.value);
            }
        }

        // 3. Important declarations: those of the sheets, then those of the
        //    `style` attribute.
        important.sort_by_key(|m| (m.inline, m.spec, m.order));
        for m in &important {
            resolved.set(m.prop, m.value);
        }
        resolved
    }
}

/// The highest specificity of the selectors that match.
fn best_match<'a>(selectors: &[Selector], n: CssNode<'a>) -> Option<Specificity> {
    selectors
        .iter()
        .filter(|s| s.matches(n))
        .map(Selector::specificity)
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(src: &str, pick: &str, host: Option<&HostContext>) -> Resolved {
        let doc = Document::parse(src.as_bytes()).unwrap();
        let idx = DocIndex::build(&doc, &mut |_, _| {});
        let id = idx.ids[pick];
        CascadeCtx {
            doc: &doc,
            idx: Some(&idx),
            host,
        }
        .resolve(id)
    }

    const NS: &str = r#"xmlns="http://www.w3.org/2000/svg""#;

    #[test]
    fn ladder() {
        let src = format!(
            r##"<svg {NS}><style>
                rect {{ fill: red; stroke: red !important; opacity: 0.1 }}
                #a {{ fill: green; opacity: 0.2 !important }}
                .c {{ fill: blue; stroke-width: 3 }}
            </style>
            <rect id="a" class="c" fill="black" stroke-width="9" color="pink"
                  style="stroke: blue; opacity: 0.3; marker: url(#m); marker-end: none"/></svg>"##
        );
        let r = resolve(&src, "a", None);
        assert_eq!(r.get("fill"), Some("green"));
        assert_eq!(r.get("stroke"), Some("red"));
        assert_eq!(r.get("opacity"), Some("0.2"));
        assert_eq!(r.get("stroke-width"), Some("3"));
        assert_eq!(r.get("color"), Some("pink"));
        // The CSS parser gives an unquoted URL as a string.
        assert_eq!(r.get("marker-start"), Some("url(\"#m\")"));
        assert_eq!(r.get("marker-end"), Some("none"));
        assert_eq!(r.get("clip-path"), None);
    }

    #[test]
    fn inline_important_wins() {
        let src = format!(
            r##"<svg {NS}><style>#a {{ fill: green !important }}</style>
            <rect id="a" style="fill: blue !important; fill: red"/></svg>"##
        );
        assert_eq!(resolve(&src, "a", None).get("fill"), Some("blue"));
    }

    #[test]
    fn host_sheets_and_ancestors() {
        let host = HostContext {
            sheets: vec![omnidoc_css::Stylesheet::parse(
                "#side rect { fill: red } #a { stroke: red } rect { opacity: 0.5 } div svg { x: y }",
            )],
            ancestors: vec![HostElement {
                tag: "div".into(),
                id: "side".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let src = format!(
            r##"<svg {NS} id="r"><style>rect {{ opacity: 0.7 }} #a {{ stroke: blue }}</style><rect id="a"/></svg>"##
        );
        let r = resolve(&src, "a", Some(&host));
        assert_eq!(r.get("fill"), Some("red"));
        // An id selector of the SVG and one of the host: the later one.
        assert_eq!(r.get("stroke"), Some("blue"));
        assert_eq!(r.get("opacity"), Some("0.7"));
        assert_eq!(resolve(&src, "r", Some(&host)).get("x"), Some("y"));
        assert_eq!(resolve(&src, "a", None).get("fill"), None);
    }
}
