//! The cascade: the declarations that match an element, in order, applied
//! to the inherited style. Port of the resolver of Go `cascade.go`.

use std::borrow::Cow;
use std::collections::HashSet;

use crate::apply::{apply_declaration, ParentFont};
use crate::customprop::is_custom_property;
use crate::dom::Node;
use crate::hints::{dir_auto_requested, presentational_hints};
use crate::longhand::{copy_longhand, longhands};
use crate::media::Media;
use crate::parse::{parse_declarations, Declaration, Stylesheet};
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
        let mut cs = self.cascade(n, &initial, FontBase::of(&initial));
        if cs.font_size_pt != initial_rem {
            let base = FontBase {
                rem_other: cs.font_size_pt,
                ..FontBase::of(&initial)
            };
            cs = self.cascade(n, &initial, base);
        }
        cs.root_font_size_pt = cs.font_size_pt;
        cs
    }

    /// The style of an element whose parent has the style `parent`.
    pub fn compute<'a, N: Node<'a>>(&self, n: N, parent: &ComputedStyle) -> ComputedStyle {
        self.cascade(n, parent, FontBase::of(parent))
    }

    fn cascade<'a, N: Node<'a>>(
        &self,
        n: N,
        parent: &ComputedStyle,
        base: FontBase,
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

        // The value of each declaration, with each `var()` substituted;
        // `None` if the substitution is not possible or gives nothing.
        let values: Vec<Option<Cow<'_, str>>> = ordered
            .iter()
            .map(|d| {
                if custom(d) || !contains_var(&d.value) {
                    return Some(Cow::Borrowed(d.value.as_str()));
                }
                substitute_vars(&d.value, &cs.custom_props)
                    .filter(|v| !v.trim().is_empty())
                    .map(Cow::Owned)
            })
            .collect();

        // A declaration with a `var()` that is invalid at computed-value
        // time (CSS Variables 1 §3.1) makes each longhand of its property
        // `unset` in its place: the inherited value of an inherited
        // property, else the initial value, which is the style before the
        // declarations. It is valid if the property accepts the
        // substituted value. A declaration with no `var()` that is not
        // valid changes nothing (it is invalid at parse time).
        let unset = cs.clone();
        let initial = ComputedStyle::initial();
        for (d, value) in ordered.iter().zip(&values) {
            // A CSS-wide keyword (CSS Cascade 4 §7.3) sets each longhand of
            // the property to the computed value of the parent (`inherit`),
            // the initial value (`initial`), or the one of the two that
            // the longhand takes when it is not given (`unset`).
            let wide = value
                .as_deref()
                .filter(|_| !custom(d))
                .and_then(|v| css_wide_source(v, parent, &initial, &unset));
            if let Some(source) = wide {
                for name in longhands(&d.property) {
                    copy_longhand(&mut cs, source, name);
                }
                continue;
            }
            let applied = value
                .as_deref()
                .is_some_and(|v| apply_with_base(&mut cs, &d.property, v, base));
            if !applied && !custom(d) && contains_var(&d.value) {
                for name in longhands(&d.property) {
                    copy_longhand(&mut cs, &unset, name);
                }
            }
        }
        cs.resolve_computed();
        cs
    }
}

/// The font values that relative font values are of. `rem` is the font
/// size of the root: for the font size itself (`rem_font`) and for the
/// other properties (`rem_other`); they differ on the root element only.
/// `em` and percentages in a font size, and `bolder` and `lighter`, are of
/// the font of the parent (`parent`).
#[derive(Debug, Clone, Copy)]
struct FontBase {
    rem_font: f64,
    rem_other: f64,
    parent: ParentFont,
}

impl FontBase {
    /// The bases of a child of an element with the style `parent`.
    fn of(parent: &ComputedStyle) -> FontBase {
        FontBase {
            rem_font: parent.root_font_size_pt,
            rem_other: parent.root_font_size_pt,
            parent: ParentFont {
                size: parent.font_size_pt,
                weight: parent.font_weight,
            },
        }
    }
}

/// The style that a CSS-wide keyword takes its values from; `None` if the
/// value is not `inherit`, `initial` or `unset`. `unset` is the style
/// before the declarations: the inherited properties of the parent and the
/// initial value of the others. (`revert` is not supported: it is not
/// valid here.)
fn css_wide_source<'s>(
    value: &str,
    parent: &'s ComputedStyle,
    initial: &'s ComputedStyle,
    unset: &'s ComputedStyle,
) -> Option<&'s ComputedStyle> {
    let v = value.trim();
    if v.eq_ignore_ascii_case("inherit") {
        Some(parent)
    } else if v.eq_ignore_ascii_case("initial") {
        Some(initial)
    } else if v.eq_ignore_ascii_case("unset") {
        Some(unset)
    } else {
        None
    }
}

/// [`apply_declaration`] with each `rem` of the value resolved.
fn apply_with_base(cs: &mut ComputedStyle, property: &str, value: &str, base: FontBase) -> bool {
    let rem = if matches!(property, "font-size" | "font") {
        base.rem_font
    } else {
        base.rem_other
    };
    apply_declaration(cs, property, &resolve_rem(value, rem), base.parent)
}

/// The style of a page margin box: the declarations applied to a base
/// style, in order, with no cascade. A relative font size is of the font
/// size of the base style.
pub fn compute_margin_box(decls: &[Declaration], base: &ComputedStyle) -> ComputedStyle {
    let mut cs = base.clone();
    let font_base = FontBase::of(base);
    for d in decls {
        apply_with_base(&mut cs, &d.property, &d.value, font_base);
    }
    cs.resolve_computed();
    cs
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
        // The counter starts at start − 1, clamped, not wrapped.
        let ol = el("ol", "", "", &[("start", "-9223372036854775808")]);
        let cs = r.compute_root(&ol);
        assert_eq!(cs.counter_reset[0].value, i64::MIN);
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
        // A later declaration applies as usual, with or without `var()`
        // (Go applied only a later one with a valid `var()`). A later one
        // that is not valid leaves the property unset.
        let r = resolver(
            "",
            "div { color: var(--none); color: red; width: var(--none); width: var(--none, 2px); \
             height: 3px; height: var(--none); height: bogus; margin-top: var(--none); \
             margin-top: 4px; margin-top: var(--none) }",
        );
        let cs = r.compute_root(&el("div", "", "", &[]));
        assert_eq!(
            (cs.color, cs.width.value, cs.height, cs.margin_top.value),
            (Rgba8::new(255, 0, 0, 255), 2.0, Length::AUTO, 0.0)
        );
        // A value is valid if the property accepts it, whatever the value
        // (Go dropped the values that were equal to its probe, 24415).
        let r = resolver(
            "",
            "div { --z: 24415; --y: 24416; z-index: var(--z); order: var(--y); \
             font-weight: var(--b); --b: bold; color: red; color: var(--c); --c: bogus }",
        );
        let cs = r.compute_root(&el("div", "", "", &[]));
        assert_eq!(
            (cs.z_index, cs.z_index_auto, cs.order, cs.bold()),
            (24415, false, 24416, true)
        );
        assert_eq!(cs.color, Rgba8::new(0, 0, 0, 255));
    }

    // CSS Cascade 4 §7.3: `inherit` takes the computed value of the parent,
    // also for a property that is not inherited and for each longhand of a
    // shorthand; `initial` the initial value; `unset` the one of the two
    // that the property takes when it is not given. Keywords are in ASCII
    // case.
    #[test]
    fn css_wide_keywords() {
        let r = resolver(
            "",
            "html { color: red; padding: 7px; font-family: mono; margin: 3px } \
             p { padding: INHERIT; color: initial; font-family: unset; margin: 1px; \
                 margin-left: unset; font-size: 20px; font-size: inherit }",
        );
        let html = el("html", "", "", &[]);
        let root = r.compute_root(&html);
        let html: &'static El = Box::leak(Box::new(html));
        let mut p = el("p", "", "", &[]);
        p.parent = Some(html);
        let cs = r.compute(&p, &root);
        let px = |v| Length::new(v, LengthUnit::Px);
        assert_eq!((cs.padding_top, cs.padding_left), (px(7.0), px(7.0)));
        assert_eq!(cs.color, Rgba8::new(0, 0, 0, 255));
        assert_eq!(cs.font_family.as_str(), "mono");
        assert_eq!((cs.margin_top, cs.margin_left), (px(1.0), px(0.0)));
        assert_eq!(cs.font_size_pt, 16.0);
    }

    // CSS Variables 1 §3.1 and Cascade 5 §1.2: an invalid `var()` in a
    // shorthand makes each of its longhands `unset` in its place; a later
    // longhand still applies. An invalid `var()` in a longhand unsets only
    // that longhand of an earlier shorthand.
    #[test]
    fn invalid_var_unsets_longhands() {
        let px = |v| Length::new(v, LengthUnit::Px);
        let r = resolver(
            "",
            "div { margin: 10px; margin: var(--none); margin-left: 5px; \
             padding: 10px; padding-top: var(--none); \
             border-top: 2px solid red; border: var(--none); border-left: 3px solid; \
             overflow-x: hidden; overflow: var(--none); \
             flex: 2 3 7px; flex-grow: var(--none); \
             background: url(a.png) red; background-image: var(--none); \
             grid-template: 10px / 20px; grid: var(--none); grid-template-rows: 30px }",
        );
        let cs = r.compute_root(&el("div", "", "", &[]));
        assert_eq!(
            (cs.margin_top, cs.margin_right, cs.margin_left),
            (px(0.0), px(0.0), px(5.0))
        );
        assert_eq!(
            (cs.padding_top, cs.padding_right, cs.padding_left),
            (px(0.0), px(10.0), px(10.0))
        );
        // The initial style `none` gives the width 0.
        let initial = ComputedStyle::initial();
        assert_eq!(
            (cs.border_top_width, &cs.border_top_style),
            (Length::ZERO, &initial.border_top_style)
        );
        assert_eq!(
            (cs.border_left_width, cs.border_left_style.as_str()),
            (px(3.0), "solid")
        );
        assert_eq!(cs.overflow.as_str(), "visible");
        assert_eq!(
            (cs.flex_grow, cs.flex_shrink, cs.flex_basis),
            (0.0, 3.0, px(7.0))
        );
        assert_eq!(
            (cs.background_image.as_str(), cs.background_color),
            ("", Rgba8::new(255, 0, 0, 255))
        );
        assert_eq!(
            (
                cs.grid_template_rows.is_empty(),
                cs.grid_template_columns.is_empty()
            ),
            (false, true)
        );

        // An inherited longhand is unset to the value of the parent.
        let r = resolver(
            "",
            "div { font: italic bold 30px/2 mono } p { font: italic 12px serif; font: var(--none); font-family: sans }",
        );
        let parent = r.compute_root(&el("div", "", "", &[]));
        let parent_el: &'static El = Box::leak(Box::new(el("div", "", "", &[])));
        let mut child = el("p", "", "", &[]);
        child.parent = Some(parent_el);
        let cs = r.compute(&child, &parent);
        assert_eq!(
            (
                cs.italic,
                cs.bold(),
                cs.font_size_pt,
                cs.font_family.as_str()
            ),
            (true, true, 30.0, "sans")
        );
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

    // CSS Fonts 4 §2.5 and CSS Values 4 §6.1.1: `em` and percentages in
    // `font-size` are of the parent's computed font size, as are `larger`
    // and `smaller`; on the root, of the initial font size.
    #[test]
    fn font_size_is_relative_to_the_parent() {
        let r = resolver(
            "",
            "html { font-size: 20px } p { font-size: 2em; font-size: 2EM } q { font-size: 150% } \
             b { font-size: larger } i { font-size: smaller } s { font: 2em/1.5em serif } \
             u { font-size: X-LARGE; line-height: 2em } a { font-size: xxx-large } \
             em { font-size: -1em } div { font-size: 2em }",
        );
        let html = el("html", "", "", &[]);
        let root = r.compute_root(&html);
        let html: &'static El = Box::leak(Box::new(html));
        let size = |tag: &'static str| {
            let mut child = el(tag, "", "", &[]);
            child.parent = Some(html);
            r.compute(&child, &root)
        };
        assert_eq!(
            [
                size("p").font_size_pt,
                size("q").font_size_pt,
                size("b").font_size_pt,
                size("i").font_size_pt,
                size("a").font_size_pt,
                size("em").font_size_pt,
            ],
            [40.0, 30.0, 24.0, 20.0 / 1.2, 48.0, 20.0]
        );
        let s = size("s");
        assert_eq!(
            (s.font_size_pt, s.line_height),
            (40.0, Length::new(60.0, LengthUnit::Pt))
        );
        let u = size("u");
        assert_eq!(
            (u.font_size_pt, u.line_height),
            (24.0, Length::new(48.0, LengthUnit::Pt))
        );
        // On the root, of the initial font size.
        assert_eq!(r.compute_root(&el("div", "", "", &[])).font_size_pt, 32.0);
        // In a margin box, of the font size of its base style.
        let mut base = ComputedStyle::initial();
        base.font_size_pt = 10.0;
        let decls = parse_declarations("font-size: 3em");
        assert_eq!(compute_margin_box(&decls, &base).font_size_pt, 30.0);
    }

    // CSS Fonts 4 §2.2: the computed weight is a number; `bolder` and
    // `lighter` are of the weight of the parent, not of an earlier
    // declaration; the bold face is for a weight above 500 (§5.2).
    #[test]
    fn font_weight_is_a_number() {
        let r = resolver(
            "",
            "html { font-weight: 300 } p { font-weight: bolder } \
             q { font-weight: 100; font-weight: bolder } b { font-weight: bolder } \
             s { font: lighter 10px serif }",
        );
        let html = el("html", "", "", &[]);
        let root = r.compute_root(&html);
        let html: &'static El = Box::leak(Box::new(html));
        let child = |tag: &'static str, parent: &ComputedStyle| {
            let mut child = el(tag, "", "", &[]);
            child.parent = Some(html);
            r.compute(&child, parent)
        };
        let p = child("p", &root);
        assert_eq!((p.font_weight, p.bold()), (400.0, false));
        // In a parent of 400 (`p`), `bolder` is 700, also after `100`.
        let q = child("q", &p);
        assert_eq!((q.font_weight, q.bold()), (700.0, true));
        let b = child("b", &q);
        assert_eq!((b.font_weight, b.bold()), (900.0, true));
        let s = child("s", &b);
        assert_eq!((s.font_weight, s.bold()), (700.0, true));
    }

    // CSS Values 4 §6.1.1: `em` is of the computed font size of the element,
    // so the order of `font-size` and the declarations that use `em` does not
    // matter; a line height in `em` or percent computes to a length, which
    // the children inherit.
    #[test]
    fn em_is_of_the_final_font_size() {
        let r = resolver(
            "",
            "html { font-size: 10px } \
             p { line-height: 2em; transform: translateX(1em) scale(2); font-size: 20px } \
             q { font: 10px/150% serif; font-size: 30px } \
             b { font-size: 40px }",
        );
        let html = el("html", "", "", &[]);
        let root = r.compute_root(&html);
        let html: &'static El = Box::leak(Box::new(html));
        let child = |tag: &'static str| {
            let mut child = el(tag, "", "", &[]);
            child.parent = Some(html);
            r.compute(&child, &root)
        };
        let p = child("p");
        assert_eq!(p.line_height, Length::new(40.0, LengthUnit::Pt));
        assert_eq!(
            (p.transform.e, p.transform.a, p.transform.em_x),
            (20.0, 2.0, 0.0)
        );
        let q = child("q");
        assert_eq!(q.line_height, Length::new(45.0, LengthUnit::Pt));
        // A child inherits the computed length, not the `em`.
        let mut b = el("b", "", "", &[]);
        b.parent = Some(html);
        let b = r.compute(&b, &p);
        assert_eq!(
            (b.font_size_pt, b.line_height),
            (40.0, Length::new(40.0, LengthUnit::Pt))
        );
        // In a margin box too.
        let decls = parse_declarations("line-height: 2em; font-size: 7px");
        assert_eq!(
            compute_margin_box(&decls, &ComputedStyle::initial()).line_height,
            Length::new(14.0, LengthUnit::Pt)
        );
    }

    // CSS Syntax 3 §4.3.7 and §4.3.6: escapes in selectors, idents,
    // strings and hashes, and unquoted URLs. `\31 0px` is the ident
    // "10px", which is not a length.
    #[test]
    fn escapes_and_urls() {
        let r = resolver(
            "",
            "p { color: r\\65 d; width: \\31 0px; content: \"\\201C\" 'a\\'b'; \
             background-image: url(a\\)b.png); border-top-color: #\\66 00 } \
             .\\31 0px { height: 5px } #a\\:b { margin-top: 2px } .x\\,y, q\\ r { margin-left: 3px }",
        );
        let cs = r.compute_root(&el("p", "a:b", "10px x,y", &[]));
        let content: Vec<&str> = cs.content.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(
            (cs.color, cs.width, content, cs.background_image.as_str()),
            (RED, Length::AUTO, vec!["\u{201C}", "a'b"], "a)b.png")
        );
        assert_eq!(cs.border_top_color, RED);
        assert_eq!(
            (cs.height, cs.margin_top, cs.margin_left),
            (
                Length::new(5.0, LengthUnit::Px),
                Length::new(2.0, LengthUnit::Px),
                Length::new(3.0, LengthUnit::Px)
            )
        );
        assert_eq!(
            r.compute_root(&el("q r", "", "", &[])).margin_left.value,
            3.0
        );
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
