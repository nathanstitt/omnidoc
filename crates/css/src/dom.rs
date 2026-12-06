//! The view of a DOM element that the cascade needs. Port of Go `dom.go`.

/// A read-only DOM element: a handle that is cheap to copy, with text that
/// lives as long as the document (`'a`). The HTML and SVG crates implement
/// it; this crate does not depend on them. The cascade is generic over the
/// type, so that selector matching has no dynamic calls.
pub trait Node<'a>: Copy {
    /// The element name as the host format gives it: lowercase for HTML, as
    /// written for SVG (`linearGradient`). Selectors compare it with no
    /// regard to case.
    fn tag(&self) -> &'a str;
    /// The `id` attribute; empty if there is none.
    fn id(&self) -> &'a str;
    /// The class list.
    fn classes(&self) -> &'a [String];
    /// The parent; `None` at the root.
    fn parent(&self) -> Option<Self>;
    /// The previous element sibling, for the `+` and `~` combinators;
    /// `None` for the first child. With the default, no sibling
    /// combinator matches.
    fn prev_sibling(&self) -> Option<Self> {
        None
    }
    /// The value of an attribute.
    fn attr(&self, key: &str) -> Option<&'a str>;
    /// The positions of the element for the structural pseudo-classes
    /// (`:first-child`, `:nth-child()`), from 1, among the element children
    /// of the parent: from the first sibling, from the last sibling, and the
    /// same two among the siblings with the tag of the element. A root gives
    /// 1 for each. With `None` (the default) no structural pseudo-class
    /// matches.
    fn sibling_index(&self) -> Option<SiblingIndex> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SiblingIndex {
    pub pos: i64,
    pub last: i64,
    pub type_pos: i64,
    pub type_last: i64,
}
