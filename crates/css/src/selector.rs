//! Selectors: compound selectors joined by the descendant combinator. Port
//! of Go `selector.go`.

use crate::dom::Node;
use crate::number::parse_integer;
use crate::token::{starts_ident, Token, TokenKind, Tokenizer};

/// A specificity (ids, classes, types). The derived order compares the
/// three in that order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Specificity {
    pub ids: i64,
    pub classes: i64,
    pub types: i64,
}

/// A structural `:nth-*()` test: position p (from 1) matches if
/// p = a·k + b for an integer k of 0 or more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NthTest {
    a: i64,
    b: i64,
    from_end: bool,
    of_type: bool,
}

impl NthTest {
    fn matches_pos(&self, p: i64) -> bool {
        if self.a == 0 {
            return p == self.b;
        }
        // In i128, so that p − b (b is clamped to the i64 range) is exact.
        let (d, a) = (i128::from(p) - i128::from(self.b), i128::from(self.a));
        d % a == 0 && d / a >= 0
    }
}

/// One element test: an optional type, and class, id and pseudo-class
/// qualifiers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct SimpleSelector {
    /// Empty for each element.
    tag: String,
    id: String,
    classes: Vec<String>,
    /// Pseudo-class names, lowercase, with no `:`.
    pseudos: Vec<String>,
    nths: Vec<NthTest>,
}

/// A combinator between two compound selectors (Selectors 4 §16).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Combinator {
    /// White space: an ancestor.
    Descendant,
    /// `>`: the parent.
    Child,
    /// `+`: the previous element sibling.
    Adjacent,
    /// `~`: a previous element sibling.
    GeneralSibling,
}

/// Compound selectors from the ancestor to the subject. The last one is
/// the element that the selector matches; `combinators[i]` joins
/// `parts[i]` and `parts[i + 1]`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selector {
    parts: Vec<SimpleSelector>,
    combinators: Vec<Combinator>,
}

impl Selector {
    pub fn specificity(&self) -> Specificity {
        let mut sp = Specificity::default();
        for p in &self.parts {
            sp.ids += i64::from(!p.id.is_empty());
            // A pseudo-class counts as a class.
            sp.classes += (p.classes.len() + p.pseudos.len() + p.nths.len()) as i64;
            sp.types += i64::from(!p.tag.is_empty());
        }
        sp
    }

    /// Reports whether the selector matches the element.
    pub fn matches<'a, N: Node<'a>>(&self, n: N) -> bool {
        !self.parts.is_empty() && self.matches_from(self.parts.len() - 1, n)
    }

    /// Reports whether `parts[..=i]` match with `parts[i]` on `n`. A
    /// descendant or general-sibling combinator tries each candidate, so
    /// that a later combinator can still match (`a > b c` with a `b`
    /// whose parent is not `a` between).
    fn matches_from<'a, N: Node<'a>>(&self, i: usize, n: N) -> bool {
        if !self.parts[i].matches(n) {
            return false;
        }
        if i == 0 {
            return true;
        }
        let rest = |m: N| self.matches_from(i - 1, m);
        match self.combinators[i - 1] {
            Combinator::Child => n.parent().is_some_and(rest),
            Combinator::Adjacent => n.prev_sibling().is_some_and(rest),
            Combinator::Descendant => {
                let mut ancestors = std::iter::successors(n.parent(), |m| m.parent());
                // With only descendant combinators before, the nearest
                // ancestor that matches is the best one: no search.
                if self.combinators[..i - 1]
                    .iter()
                    .all(|c| *c == Combinator::Descendant)
                {
                    ancestors
                        .find(|m| self.parts[i - 1].matches(*m))
                        .is_some_and(rest)
                } else {
                    ancestors.any(rest)
                }
            }
            Combinator::GeneralSibling => {
                std::iter::successors(n.prev_sibling(), |m| m.prev_sibling()).any(rest)
            }
        }
    }
}

impl SimpleSelector {
    fn matches<'a, N: Node<'a>>(&self, n: N) -> bool {
        // HTML tags are lowercase already. SVG names are as written, and no
        // two SVG names differ only in case.
        if !self.tag.is_empty() && !self.tag.eq_ignore_ascii_case(n.tag()) {
            return false;
        }
        if !self.id.is_empty() && self.id != n.id() {
            return false;
        }
        self.classes.iter().all(|c| n.classes().contains(c))
            && self.pseudos.iter().all(|p| match_pseudo_class(p, n))
            && self.nths.iter().all(|t| {
                structural_pos(n, t.of_type, t.from_end).is_some_and(|pos| t.matches_pos(pos))
            })
    }
}

fn structural_pos<'a, N: Node<'a>>(n: N, of_type: bool, from_end: bool) -> Option<i64> {
    let si = n.sibling_index().filter(|si| si.pos >= 1)?;
    Some(match (of_type, from_end) {
        (true, true) => si.type_last,
        (true, false) => si.type_pos,
        (false, true) => si.last,
        (false, false) => si.pos,
    })
}

/// A pseudo-class in a static render with no history: `:link` is a link with
/// an `href`; `:visited` and the dynamic classes (`:hover`, `:focus`) match
/// nothing, so their rules do not apply.
fn match_pseudo_class<'a, N: Node<'a>>(p: &str, n: N) -> bool {
    let first = |of_type| structural_pos(n, of_type, false) == Some(1);
    let last = |of_type| structural_pos(n, of_type, true) == Some(1);
    match p {
        "link" => {
            matches!(n.tag(), "a" | "area" | "link")
                && n.attr("href").is_some_and(|h| !h.is_empty())
        }
        // `:root { --brand: … }` is the usual place for custom properties.
        "root" => n.parent().is_none(),
        "first-child" => first(false),
        "last-child" => last(false),
        "only-child" => first(false) && last(false),
        "first-of-type" => first(true),
        "last-of-type" => last(true),
        "only-of-type" => first(true) && last(true),
        _ => false,
    }
}

/// A selector construct that this parser does not have. The selector that
/// uses it is dropped, so its rule never matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unsupported {
    Attribute,
    Namespace,
}

impl Unsupported {
    /// The name in the log message.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Unsupported::Attribute => "attribute selector ([...])",
            Unsupported::Namespace => "namespace selector (|)",
        }
    }
}

/// A token of a selector, and its source range.
struct SelToken<'a> {
    tok: Token<'a>,
    start: usize,
    end: usize,
}

/// The tokens of a selector list, split at the commas that are not in
/// parentheses.
fn selector_groups(src: &str) -> Vec<Vec<SelToken<'_>>> {
    let mut tz = Tokenizer::new(src);
    let mut groups = vec![Vec::new()];
    let mut depth = 0u32;
    loop {
        let tok = tz.next();
        match tok.kind {
            TokenKind::Eof => return groups,
            TokenKind::Comma if depth == 0 => {
                groups.push(Vec::new());
                continue;
            }
            TokenKind::LParen => depth += 1,
            TokenKind::RParen => depth = depth.saturating_sub(1),
            _ => {}
        }
        let (start, end) = (tz.start, tz.pos);
        if let Some(group) = groups.last_mut() {
            group.push(SelToken { tok, start, end });
        }
    }
}

/// The first unsupported construct of a selector. Tokens in parentheses
/// are not examined.
fn unsupported_construct_in(tokens: &[SelToken]) -> Option<Unsupported> {
    let mut depth = 0u32;
    for t in tokens {
        match t.tok.kind {
            TokenKind::LParen => depth += 1,
            TokenKind::RParen => depth = depth.saturating_sub(1),
            TokenKind::Delim if depth == 0 => match t.tok.text {
                "[" => return Some(Unsupported::Attribute),
                "|" => return Some(Unsupported::Namespace),
                _ => {}
            },
            _ => {}
        }
    }
    None
}

/// Parses a selector list. A selector that is malformed or not supported is
/// dropped; the others of the list stay. The second result has, for each
/// selector that was dropped for an unsupported construct, the name of the
/// construct and the selector text. Names are read with their escapes
/// decoded (CSS Syntax 3 §4.3.7), so `.\31 0px` is the class `10px`.
pub(crate) fn parse_selector_list(src: &str) -> (Vec<Selector>, Vec<(&'static str, String)>) {
    let (mut out, mut diag) = (Vec::new(), Vec::new());
    for group in selector_groups(src) {
        match parse_one_selector(&group) {
            Some(sel) => out.push(sel),
            None => {
                if let Some(c) = unsupported_construct_in(&group) {
                    let text = match (group.first(), group.last()) {
                        (Some(first), Some(last)) => src[first.start..last.end].trim(),
                        _ => "",
                    };
                    diag.push((c.name(), text.to_string()));
                }
            }
        }
    }
    (out, diag)
}

/// Parses one selector: compound selectors (`div.intro#lead`, `a:link`,
/// `*`) with white space between them. A pseudo-element (`::name`, and
/// `:before`, `:after`, `:first-line`, `:first-letter`) and a functional
/// pseudo-class other than `:nth-*()` make the selector invalid.
fn parse_one_selector(tokens: &[SelToken]) -> Option<Selector> {
    let mut parts = Vec::new();
    let mut combinators = Vec::new();
    // The compound selector that is being read; `None` between two.
    let mut cur: Option<SimpleSelector> = None;
    // The combinator after the last compound selector, if it is not white
    // space.
    let mut pending: Option<Combinator> = None;
    let mut i = 0;
    while let Some(t) = tokens.get(i) {
        i += 1;
        let kind = t.tok.kind;
        if kind == TokenKind::Whitespace {
            parts.extend(cur.take());
            continue;
        }
        let combinator = match (kind, t.tok.text) {
            (TokenKind::Delim, ">") => Some(Combinator::Child),
            (TokenKind::Delim, "+") => Some(Combinator::Adjacent),
            (TokenKind::Delim, "~") => Some(Combinator::GeneralSibling),
            _ => None,
        };
        if let Some(c) = combinator {
            parts.extend(cur.take());
            // A combinator needs a compound selector on each side.
            if parts.is_empty() || pending.is_some() {
                return None;
            }
            pending = Some(c);
            continue;
        }
        if cur.is_none() && !parts.is_empty() {
            combinators.push(pending.take().unwrap_or(Combinator::Descendant));
        }
        let start = cur.is_none();
        let ss = cur.get_or_insert_with(SimpleSelector::default);
        match kind {
            TokenKind::Ident if start => ss.tag = t.tok.value.to_string(),
            TokenKind::Delim if start && t.tok.text == "*" => {}
            // Selectors 4 §16: an id selector is a hash token of type "id";
            // `#123` is not one.
            TokenKind::Hash if starts_ident(t.tok.text) => ss.id = t.tok.value.to_string(),
            TokenKind::Delim if t.tok.text == "." => {
                let name = tokens.get(i).filter(|n| n.tok.kind == TokenKind::Ident)?;
                i += 1;
                ss.classes.push(name.tok.value.to_string());
            }
            TokenKind::Colon => {
                let name = tokens.get(i).filter(|n| n.tok.kind == TokenKind::Ident)?;
                i += 1;
                let lower = name.tok.value.to_ascii_lowercase();
                if matches!(
                    lower.as_str(),
                    "before" | "after" | "first-line" | "first-letter"
                ) {
                    return None;
                }
                if tokens.get(i).map(|n| n.tok.kind) != Some(TokenKind::LParen) {
                    ss.pseudos.push(lower);
                    continue;
                }
                // The argument is the text of the tokens up to the
                // matching `)` (the token at `i` is the `(`).
                let (mut depth, mut close) = (0u32, i);
                loop {
                    match tokens.get(close)?.tok.kind {
                        TokenKind::LParen => depth += 1,
                        TokenKind::RParen => depth -= 1,
                        _ => {}
                    }
                    if depth == 0 {
                        break;
                    }
                    close += 1;
                }
                let arg: String = tokens[i + 1..close].iter().map(|n| n.tok.text).collect();
                i = close + 1;
                ss.nths.push(parse_nth_pseudo(&lower, &arg)?);
            }
            _ => return None,
        }
    }
    parts.extend(cur);
    (!parts.is_empty() && pending.is_none()).then_some(Selector { parts, combinators })
}

fn parse_nth_pseudo(name: &str, arg: &str) -> Option<NthTest> {
    let (from_end, of_type) = match name {
        "nth-child" => (false, false),
        "nth-last-child" => (true, false),
        "nth-of-type" => (false, true),
        "nth-last-of-type" => (true, true),
        _ => return None,
    };
    let (a, b) = parse_an_plus_b(arg)?;
    Some(NthTest {
        a,
        b,
        from_end,
        of_type,
    })
}

/// The An+B syntax: `even`, `odd`, `5`, `n`, `-n+3`, `2n`, `2n+1`, `3n-2`,
/// with optional space around the sign.
fn parse_an_plus_b(src: &str) -> Option<(i64, i64)> {
    let s = src.trim().to_ascii_lowercase();
    match s.as_str() {
        "even" => return Some((2, 0)),
        "odd" => return Some((2, 1)),
        "" => return None,
        _ => {}
    }
    let Some(n) = s.find('n') else {
        return Some((0, parse_integer(&s)?));
    };
    let a = match s[..n].trim() {
        "" | "+" => 1,
        "-" => -1,
        coef => parse_integer(coef)?,
    };
    let rest = s[n + 1..].trim();
    if rest.is_empty() {
        return Some((a, 0));
    }
    let sign = match rest.as_bytes()[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    // The sign is separate: `2n+-3` is invalid.
    let v = parse_integer(rest[1..].trim()).filter(|&v| v >= 0)?;
    Some((a, sign * v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dom::SiblingIndex;

    struct El {
        tag: &'static str,
        id: &'static str,
        classes: Vec<String>,
        parent: Option<Box<El>>,
        pos: i64,
        href: Option<&'static str>,
        prev: Option<Box<El>>,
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
            self.parent.as_deref()
        }
        fn attr(&self, key: &str) -> Option<&'a str> {
            (key == "href").then_some(self.href).flatten()
        }
        fn prev_sibling(&self) -> Option<&'a El> {
            self.prev.as_deref()
        }
        fn sibling_index(&self) -> Option<SiblingIndex> {
            Some(SiblingIndex {
                pos: self.pos,
                last: 4 - self.pos,
                type_pos: 1,
                type_last: 1,
            })
        }
    }

    fn el(
        tag: &'static str,
        id: &'static str,
        classes: &[&str],
        pos: i64,
        parent: Option<El>,
    ) -> El {
        El {
            tag,
            id,
            classes: classes.iter().map(|c| c.to_string()).collect(),
            parent: parent.map(Box::new),
            pos,
            href: None,
            prev: None,
        }
    }

    fn sel(src: &str) -> Selector {
        let (mut sels, _) = parse_selector_list(src);
        assert_eq!(sels.len(), 1, "{src}");
        sels.remove(0)
    }

    // Go TestSelectorMatch*, TestSpecificity*.
    #[test]
    fn matching_and_specificity() {
        let body = el("body", "", &[], 1, None);
        let div = el("div", "main", &["a", "b"], 1, Some(body));
        let p = el("p", "", &["x"], 2, Some(div));
        assert!(sel("p").matches(&p) && sel("*").matches(&p) && sel("P.x").matches(&p));
        assert!(
            sel("div p").matches(&p)
                && sel("body p").matches(&p)
                && sel("body #main .x").matches(&p)
        );
        assert!(
            !sel("p div").matches(&p) && !sel("div.c p").matches(&p) && !sel("#main").matches(&p)
        );
        assert!(sel("div.a.b p:nth-child(2)").matches(&p) && sel("p:nth-child(even)").matches(&p));
        assert!(!sel("p:first-child").matches(&p) && sel("p:nth-last-child(n+2)").matches(&p));
        assert!(sel("p:only-of-type").matches(&p) && !sel("p:hover").matches(&p));
        assert!(!sel("p:root").matches(&p));
        assert_eq!(
            sel("body #main .x:first-child p").specificity(),
            Specificity {
                ids: 1,
                classes: 2,
                types: 2
            }
        );
        assert!(
            Specificity {
                ids: 0,
                classes: 9,
                types: 9
            } < Specificity {
                ids: 1,
                classes: 0,
                types: 0
            }
        );
    }

    #[test]
    fn link() {
        let mut a = el("a", "", &[], 1, None);
        assert!(!sel("a:link").matches(&a));
        a.href = Some("x");
        assert!(
            sel("a:link").matches(&a) && !sel("a:visited").matches(&a) && sel(":root").matches(&a)
        );
    }

    // Go TestParseSelectorListDiag*, TestUnsupportedConstruct*.
    #[test]
    fn dropped_selectors() {
        // White space in `:nth-child(2n + 1)` is valid (Go split the
        // selector there, and dropped it).
        let (sels, diag) = parse_selector_list("a > b, p, li:nth-child(2n+1), x[y], q::before, r:not(.a), s+t, u~v, w|x, :nth-child(2n + 1)");
        assert_eq!(sels.len(), 6);
        let names: Vec<_> = diag.iter().map(|d| d.0).collect();
        assert_eq!(
            names,
            ["attribute selector ([...])", "namespace selector (|)"]
        );
        assert_eq!(diag[0].1, "x[y]");
        // A combinator needs a compound selector on each side.
        for bad in ["> a", "a >", "a > > b", "a + ~ b", "+"] {
            let (sels, _) = parse_selector_list(bad);
            assert!(sels.is_empty(), "{bad}");
        }
    }

    // Selectors 4 §16: `>` takes the parent, `+` the previous element
    // sibling, `~` a previous element sibling; a descendant combinator
    // before them tries each ancestor.
    #[test]
    fn combinators() {
        // body > div#main > (h1, p.x, p.y). The test `El` keeps its parent
        // and its sibling by value: each element gets its own copy.
        let parent = || {
            let body = el("body", "", &[], 1, None);
            Some(el("div", "main", &[], 1, Some(body)))
        };
        let px = || {
            let mut p = el("p", "", &["x"], 2, parent());
            p.prev = Some(Box::new(el("h1", "", &[], 1, parent())));
            p
        };
        let p = px();
        let mut py = el("p", "", &["y"], 3, parent());
        py.prev = Some(Box::new(px()));
        assert!(sel("body > div > p").matches(&p) && sel("div>p.x").matches(&p));
        assert!(!sel("body > p").matches(&p) && sel("body p").matches(&p));
        assert!(sel("h1 + p").matches(&p) && !sel("h1 + p").matches(&py));
        assert!(sel("h1 ~ p").matches(&py) && sel("h1 ~ p.y").matches(&py));
        assert!(sel("body > div > h1 + p ~ p").matches(&py));
        assert!(!sel("p ~ h1").matches(&p));
        let section = el("section", "", &[], 1, None);
        let c = el("div", "", &["c"], 1, Some(section));
        let inner = el("div", "", &[], 1, Some(c));
        let deep = el("p", "", &[], 1, Some(inner));
        // The nearest `div` is not the child of `section`; the next one is.
        assert!(sel("section > div p").matches(&deep));
        assert!(!sel("section > div > p").matches(&deep));
    }

    // Selectors 4 §16 and CSS Syntax 3 §4.3.9: only a hash of type "id"
    // (its name starts an ident) is an id selector.
    #[test]
    fn id_selectors_need_an_id_hash() {
        for bad in ["#123", "#-1", "p#1a", "#"] {
            let (sels, _) = parse_selector_list(bad);
            assert!(sels.is_empty(), "{bad}");
        }
        for good in ["#a1", "#-a", "#\\31 23", "#_x", "#--"] {
            let (sels, _) = parse_selector_list(good);
            assert_eq!(sels.len(), 1, "{good}");
        }
    }

    #[test]
    fn an_plus_b() {
        for (src, want) in [
            ("even", Some((2, 0))),
            (" ODD ", Some((2, 1))),
            ("5", Some((0, 5))),
            ("-3", Some((0, -3))),
            ("n", Some((1, 0))),
            ("-n+3", Some((-1, 3))),
            ("2n", Some((2, 0))),
            ("2n + 1", Some((2, 1))),
            ("3n-2", Some((3, -2))),
            ("+n", Some((1, 0))),
            ("2n+-3", None),
            ("2n3", None),
            ("x", None),
            ("", None),
        ] {
            assert_eq!(parse_an_plus_b(src), want, "{src}");
        }
        let t = NthTest {
            a: -1,
            b: 3,
            from_end: false,
            of_type: false,
        };
        assert!(t.matches_pos(1) && t.matches_pos(3) && !t.matches_pos(4));
        // CSS Values 4 §5.2: an integer out of range is clamped, and the
        // test does not wrap: p − b of `n-99999999999999999999` is above
        // the i64 range, and of `-2n+9223372036854775807` is near it.
        assert_eq!(
            parse_an_plus_b("n-99999999999999999999"),
            Some((1, -i64::MAX))
        );
        let t = |a, b| NthTest {
            a,
            b,
            from_end: false,
            of_type: false,
        };
        assert!(t(1, -i64::MAX).matches_pos(5));
        assert!(t(1, i64::MIN).matches_pos(5));
        assert!(!t(-2, i64::MAX).matches_pos(2) && t(-2, i64::MAX).matches_pos(1));
        assert!(!t(i64::MIN, 1).matches_pos(i64::MAX));
    }
}
