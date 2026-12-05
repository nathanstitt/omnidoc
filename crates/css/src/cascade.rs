//! The cascade: the declarations that match an element, in order, applied
//! to the inherited style. Port of the resolver of Go `cascade.go`.

use std::collections::HashSet;
use std::sync::OnceLock;

use crate::apply::apply_declaration;
use crate::customprop::{is_custom_property, CustomProps};
use crate::dom::Node;
use crate::hints::{dir_auto_requested, presentational_hints};
use crate::media::Media;
use crate::parse::{parse_declarations, Declaration, Stylesheet};
use crate::port::Perturb;
use crate::selector::Specificity;
use crate::style::ComputedStyle;
use crate::value::resolve_rem;
use crate::varsubst::{contains_var, substitute_vars};

/// Where a stylesheet comes from. In the normal cascade the order is: user
/// agent, presentational hints, author. For `!important` declarations the
/// user agent is above the author.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    UserAgent,
    PresentationalHint,
    Author,
}

#[derive(Debug, Clone)]
pub struct OriginSheet {
    pub sheet: Stylesheet,
    pub origin: Origin,
}

/// The specificity of an `!important` declaration of a `style` attribute:
/// above each selector.
const INLINE_IMPORTANT_IDS: i64 = 1 << 20;

/// Computes the style of elements from a list of stylesheets.
pub struct Resolver {
    sheets: Vec<OriginSheet>,
    media: Media,
}

struct Matched<'a> {
    decl: &'a Declaration,
    origin: Origin,
    spec: Specificity,
    order: usize,
}

impl Resolver {
    /// A resolver for the screen media type. Each selector construct that
    /// is not supported and that an author sheet uses is logged one time.
    pub fn new(sheets: Vec<OriginSheet>) -> Resolver {
        let r = Resolver {
            sheets,
            media: Media::Screen,
        };
        r.report_unsupported();
        r
    }

    fn log(&self, message: impl FnOnce() -> String) {
        tracing::warn!("{}", message());
    }

    fn report_unsupported(&self) {
        let mut seen: HashSet<&str> = HashSet::new();
        let author = self.sheets.iter().filter(|s| s.origin == Origin::Author);
        for u in author.flat_map(|s| &s.sheet.unsupported) {
            if !seen.insert(&u.construct) {
                continue;
            }
            self.log(|| {
                let effect = if u.descriptor {
                    "the face still loads, but the descriptor has no effect"
                } else {
                    "rules using it are ignored"
                };
                format!(
                    "css: {} is not supported; {effect} (first: {:?})",
                    u.construct, u.selector
                )
            });
        }
    }

    /// Sets the media type: rules of an `@media` block for another type do
    /// not apply.
    pub fn set_media(&mut self, media: Media) {
        self.media = media;
    }

    /// The style of the root element. Its font size is the `rem` of its
    /// own declarations (other than the font size) and of each descendant.
    pub fn compute_root<'a, N: Node<'a>>(&self, n: N) -> ComputedStyle {
        let initial = ComputedStyle::initial();
        let initial_rem = initial.root_font_size_pt;
        let mut cs = self.cascade(n, &initial, RemBase::all(initial_rem));
        if cs.font_size_pt != initial_rem {
            let rem = RemBase {
                font: initial_rem,
                other: cs.font_size_pt,
            };
            cs = self.cascade(n, &initial, rem);
        }
        cs.root_font_size_pt = cs.font_size_pt;
        cs
    }

    /// The style of an element whose parent has the style `parent`.
    pub fn compute<'a, N: Node<'a>>(&self, n: N, parent: &ComputedStyle) -> ComputedStyle {
        self.cascade(n, parent, RemBase::all(parent.root_font_size_pt))
    }

    fn cascade<'a, N: Node<'a>>(
        &self,
        n: N,
        parent: &ComputedStyle,
        rem: RemBase,
    ) -> ComputedStyle {
        let mut cs = ComputedStyle::inherit_from(parent);

        // The declarations of each rule that matches, in source order.
        let (mut normal, mut important): (Vec<Matched>, Vec<Matched>) = (Vec::new(), Vec::new());
        let mut order = 0;
        for origin_sheet in &self.sheets {
            for rule in &origin_sheet.sheet.rules {
                if rule.media != Media::All && rule.media != self.media {
                    continue;
                }
                // The most specific selector of the rule that matches.
                let Some(spec) = rule
                    .selectors
                    .iter()
                    .filter(|s| s.matches(n))
                    .map(|s| s.specificity())
                    .max()
                else {
                    continue;
                };
                for decl in &rule.declarations {
                    let m = Matched {
                        decl,
                        origin: origin_sheet.origin,
                        spec,
                        order,
                    };
                    if decl.important {
                        &mut important
                    } else {
                        &mut normal
                    }
                    .push(m);
                    order += 1;
                }
            }
        }
        let hints = presentational_hints(n);
        for decl in &hints {
            normal.push(Matched {
                decl,
                origin: Origin::PresentationalHint,
                spec: Specificity::default(),
                order,
            });
            order += 1;
        }
        if dir_auto_requested(n) {
            self.log(|| {
                format!(
                    "css: dir=\"auto\" on <{}> not supported; using the inherited direction",
                    n.tag()
                )
            });
        }

        let normal_rank = |o: Origin| match o {
            Origin::Author => 2,
            Origin::PresentationalHint => 1,
            Origin::UserAgent => 0,
        };
        let important_rank = |o: Origin| if o == Origin::UserAgent { 4 } else { 3 };
        normal.sort_by_key(|m| (normal_rank(m.origin), m.spec, m.order));

        // Custom properties first: a `var()` in a normal property can refer
        // to a custom property of each origin and importance. The
        // `!important` list is not sorted yet, and has no declaration of
        // the `style` attribute yet; that is the order in Go.
        let inline = n.attr("style").map(parse_declarations).unwrap_or_default();
        let custom = |d: &Declaration| is_custom_property(&d.property);
        let normal_custom = normal.iter().map(|m| m.decl).filter(|d| custom(d));
        let inline_custom = inline.iter().filter(|d| custom(d) && !d.important);
        let important_custom = important.iter().map(|m| m.decl).filter(|d| custom(d));
        for d in normal_custom.chain(inline_custom).chain(important_custom) {
            cs.custom_props.set(&d.property, &d.value);
        }

        // The final order: normal declarations, the `style` attribute, then
        // `!important` declarations (of the `style` attribute last).
        let mut ordered: Vec<&Declaration> = normal.iter().map(|m| m.decl).collect();
        for decl in &inline {
            if decl.important {
                let spec = Specificity {
                    ids: INLINE_IMPORTANT_IDS,
                    ..Default::default()
                };
                important.push(Matched {
                    decl,
                    origin: Origin::Author,
                    spec,
                    order,
                });
                order += 1;
            } else {
                ordered.push(decl);
            }
        }
        important.sort_by_key(|m| (important_rank(m.origin), m.spec, m.order));
        ordered.extend(important.iter().map(|m| m.decl));

        // A declaration with a `var()` that is invalid at computed-value
        // time makes its property behave as `unset`: the declarations
        // before it do not apply. A later valid one applies again.
        let mut invalidated: Option<HashSet<&str>> = None;
        for d in ordered
            .iter()
            .filter(|d| !custom(d) && contains_var(&d.value))
        {
            if !decl_survives_substitution(d, &cs.custom_props, rem) {
                invalidated
                    .get_or_insert_with(HashSet::new)
                    .insert(&d.property);
            } else if let Some(set) = &mut invalidated {
                set.remove(d.property.as_str());
            }
        }

        for d in ordered {
            if invalidated
                .as_ref()
                .is_some_and(|set| set.contains(d.property.as_str()))
            {
                continue;
            }
            if !contains_var(&d.value) {
                apply_with_rem(&mut cs, &d.property, &d.value, rem);
            } else if let Some(value) = substitute_vars(&d.value, &cs.custom_props) {
                apply_with_rem(&mut cs, &d.property, &value, rem);
            }
        }
        cs
    }
}

/// The font size that `rem` is: for the font size itself, and for the other
/// properties. They differ on the root element only.
#[derive(Debug, Clone, Copy)]
struct RemBase {
    font: f64,
    other: f64,
}

impl RemBase {
    fn all(px: f64) -> RemBase {
        RemBase {
            font: px,
            other: px,
        }
    }
}

/// [`apply_declaration`] with each `rem` of the value resolved.
fn apply_with_rem(cs: &mut ComputedStyle, property: &str, value: &str, rem: RemBase) {
    let base = if matches!(property, "font-size" | "font") {
        rem.font
    } else {
        rem.other
    };
    apply_declaration(cs, property, &resolve_rem(value, base));
}

/// The style of a page margin box: the declarations applied to a base
/// style, in order, with no cascade.
pub fn compute_margin_box(decls: &[Declaration], base: &ComputedStyle) -> ComputedStyle {
    let mut cs = base.clone();
    let rem = RemBase::all(base.root_font_size_pt);
    for d in decls {
        apply_with_rem(&mut cs, &d.property, &d.value, rem);
    }
    cs
}

/// The two probe styles: the initial style with each field changed to a
/// value that a declaration does not normally give (see [`Perturb`]).
fn probes() -> &'static [ComputedStyle; 2] {
    static PROBES: OnceLock<[ComputedStyle; 2]> = OnceLock::new();
    PROBES.get_or_init(|| {
        [false, true].map(|alt| {
            let mut cs = ComputedStyle::initial();
            cs.perturb(alt);
            cs
        })
    })
}

/// Reports whether a declaration with a `var()` is valid after
/// substitution: the substitution is possible, its result is not empty, and
/// the property accepts the result.
///
/// "The property accepts the result" is measured: the declaration is
/// applied to a probe style, and it is accepted if the probe changes. Go
/// uses one probe whose enumeration fields have values out of range; here
/// two probes have two different variants, and a change of one of them is
/// a change. The other fields of the two probes are those of Go, so a
/// declaration that sets a field to the probe value (for example
/// `z-index: 24415`) is "not accepted", as in Go.
fn decl_survives_substitution(d: &Declaration, props: &CustomProps, rem: RemBase) -> bool {
    let Some(value) = substitute_vars(&d.value, props) else {
        return false;
    };
    if value.trim().is_empty() {
        return false;
    }
    probes().iter().any(|before| {
        let mut probe = before.clone();
        apply_with_rem(&mut probe, &d.property, &value, rem);
        probe != *before
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Length, LengthUnit};
    use omnidoc_render::Rgba8;

    struct El {
        tag: &'static str,
        id: &'static str,
        classes: Vec<String>,
        attrs: Vec<(&'static str, &'static str)>,
        parent: Option<&'static El>,
    }

    impl<'a> Node<'a> for &'a El {
        fn tag(&self) -> &'a str {
            self.tag
        }
        fn id(&self) -> &'a str {
            self.id
        }
        fn classes(&self) -> &'a [String] {
            &self.classes
        }
        fn parent(&self) -> Option<&'a El> {
            self.parent
        }
        fn attr(&self, key: &str) -> Option<&'a str> {
            self.attrs.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
        }
    }

    fn el(
        tag: &'static str,
        id: &'static str,
        class: &str,
        attrs: &[(&'static str, &'static str)],
    ) -> El {
        El {
            tag,
            id,
            classes: class.split_whitespace().map(String::from).collect(),
            attrs: attrs.to_vec(),
            parent: None,
        }
    }

    fn resolver(ua: &str, author: &str) -> Resolver {
        Resolver::new(vec![
            OriginSheet {
                sheet: Stylesheet::parse(ua),
                origin: Origin::UserAgent,
            },
            OriginSheet {
                sheet: Stylesheet::parse(author),
                origin: Origin::Author,
            },
        ])
    }

    const RED: Rgba8 = Rgba8::new(255, 0, 0, 255);
    const BLUE: Rgba8 = Rgba8::new(0, 0, 255, 255);
    const GREEN: Rgba8 = Rgba8::new(0, 128, 0, 255);

    // Go TestCascade*: origin, specificity, order, importance.
    #[test]
    fn cascade_order() {
        let r = resolver(
            "p { color: red; display: block } p { margin-top: 9px !important }",
            "p { color: blue } .x { color: green } p.x { margin-top: 1px } #i { width: 5px } p { width: 6px }",
        );
        let cs = r.compute_root(&el("p", "i", "x", &[]));
        assert_eq!((cs.color, cs.display.as_str()), (GREEN, "block"));
        // An important declaration of the user agent wins.
        assert_eq!((cs.margin_top.value, cs.width.value), (9.0, 5.0));
        let cs = r.compute_root(&el(
            "p",
            "",
            "",
            &[("style", "color: red; width: 1px !important")],
        ));
        assert_eq!((cs.color, cs.width.value), (RED, 1.0));
        let r = resolver(
            "",
            "p { color: blue !important } p { color: red } @media print { p { width: 3px } }",
        );
        let p = el("p", "", "", &[("style", "color: green")]);
        assert_eq!(
            (r.compute_root(&p).color, r.compute_root(&p).width),
            (BLUE, Length::AUTO)
        );
    }

    // Go TestInherit*, TestPresentationalHints*.
    #[test]
    fn inheritance_and_hints() {
        let r = resolver("td { color: red }", "table { color: blue; width: 10px }");
        let table = el(
            "table",
            "",
            "",
            &[
                ("bgcolor", "0f0"),
                ("width", "50%"),
                ("cellpadding", "4"),
                ("border", "1"),
            ],
        );
        let table_style = r.compute_root(&table);
        // The author rule is above the `width` hint.
        assert_eq!(
            (
                table_style.background_color.g,
                table_style.width.value,
                table_style.border_top_style.as_str()
            ),
            (255, 10.0, "outset")
        );
        let table: &'static El = Box::leak(Box::new(table));
        let mut td = el("td", "", "", &[("align", "CENTER"), ("nowrap", "")]);
        td.parent = Some(table);
        let cs = r.compute(&td, &table_style);
        assert_eq!(
            (cs.color, cs.text_align.as_str(), cs.white_space.as_str()),
            (RED, "center", "nowrap")
        );
        assert_eq!(
            (cs.padding_left.value, cs.border_left_width.value, cs.width),
            (4.0, 1.0, Length::AUTO)
        );
    }

    // Go TestCustomProperties*, TestVarInvalidAtComputedValueTime*.
    #[test]
    fn custom_properties() {
        let r = resolver("", ":root { --w: 4px; --c: blue; --bad: notacolor } div { width: var(--w); color: var(--c) }");
        let root = el("div", "", "", &[]);
        let cs = r.compute_root(&root);
        assert_eq!(
            (cs.width, cs.color, cs.custom_props.get("--w")),
            (Length::new(4.0, LengthUnit::Px), BLUE, Some("4px"))
        );
        // The child inherits the properties; its own declaration replaces
        // one of them.
        let root: &'static El = Box::leak(Box::new(root));
        let mut child = el("div", "", "", &[("style", "--w: 7px")]);
        child.parent = Some(root);
        assert_eq!(r.compute(&child, &cs).width.value, 7.0);

        // A `var()` that gives an invalid value makes the property `unset`:
        // the declaration before it does not apply.
        let r = resolver("", "div { --bad: notacolor; color: red; color: var(--bad); width: 1px; width: var(--none) }");
        let cs = r.compute_root(&el("div", "", "", &[]));
        assert_eq!(
            (cs.color, cs.width),
            (Rgba8::new(0, 0, 0, 255), Length::AUTO)
        );
        // Only a later declaration with a valid `var()` makes the property
        // valid again; a later declaration with no `var()` does not (as in
        // Go).
        let r = resolver(
            "",
            "div { color: var(--none); color: red; width: var(--none); width: var(--none, 2px) }",
        );
        let cs = r.compute_root(&el("div", "", "", &[]));
        assert_eq!((cs.color, cs.width.value), (Rgba8::new(0, 0, 0, 255), 2.0));
        // The probe value of Go: `z-index: 24415` through a `var()` is
        // "not accepted".
        let r = resolver(
            "",
            "div { --z: 24415; --y: 24416; z-index: var(--z); order: var(--y) }",
        );
        let cs = r.compute_root(&el("div", "", "", &[]));
        assert_eq!((cs.z_index, cs.z_index_auto, cs.order), (0, true, 24416));
    }

    // CSS Values 4 §6.1.1: `rem` is the font size of the root element. On
    // the root, `font-size` in `rem` uses the initial font size.
    #[test]
    fn rem_is_the_root_font_size() {
        let r = resolver(
            "",
            "html { width: 2rem; font-size: 20px; height: 2em } p { font-size: 10px; width: 2rem; margin-top: 1REM } \
             q { font-size: 2rem; background-image: url(2rem.png) }",
        );
        let html = el("html", "", "", &[]);
        let root = r.compute_root(&html);
        assert_eq!(
            (root.font_size_pt, root.width, root.height),
            (
                20.0,
                Length::new(40.0, LengthUnit::Px),
                Length::new(2.0, LengthUnit::Em)
            )
        );
        let html: &'static El = Box::leak(Box::new(html));
        let mut p = el("p", "", "", &[]);
        p.parent = Some(html);
        let cs = r.compute(&p, &root);
        assert_eq!(
            (cs.width, cs.margin_top),
            (
                Length::new(40.0, LengthUnit::Px),
                Length::new(20.0, LengthUnit::Px)
            )
        );
        let mut q = el("q", "", "", &[]);
        q.parent = Some(html);
        let cs = r.compute(&q, &root);
        assert_eq!(
            (cs.font_size_pt, cs.background_image.as_str()),
            (40.0, "2rem.png")
        );
        let root = r.compute_root(&el("q", "", "", &[]));
        assert_eq!(root.font_size_pt, 32.0);
    }

    #[test]
    fn logs_and_margin_boxes() {
        let sheet = Stylesheet::parse("a > b { x: y } c > d { x: y } e[f] { x: y } @font-face { font-family: F; src: url(f); font-display: swap }");
        let logs = omnidoc_testlog::lines(|| {
            let r = Resolver::new(vec![OriginSheet {
                sheet,
                origin: Origin::Author,
            }]);
            r.compute_root(&el("p", "", "", &[("dir", " AUTO ")]));
        });
        assert_eq!(logs.len(), 4);
        assert!(logs[0].contains("child combinator") && logs[0].contains("a > b"));
        assert!(logs[2].contains("descriptor has no effect") && logs[3].contains("dir=\"auto\""));

        let decls = parse_declarations("color: red; font-size: 9px");
        let cs = compute_margin_box(&decls, &ComputedStyle::initial());
        assert_eq!((cs.color, cs.font_size_pt), (RED, 9.0));
    }
}
