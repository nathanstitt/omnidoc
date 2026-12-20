//! The box tree.

use std::collections::BTreeMap;
use std::sync::Arc;

use omnidoc_css::ComputedStyle;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoxKind {
    #[default]
    Block,
    Inline,
    /// An anonymous block around a run of inline content.
    AnonBlock,
    AnonInline,
    AnonTablePart,
    AnonFlexItem,
    AnonGridItem,
    /// An image, an inline SVG or a form control.
    Replaced,
    Text,
}

impl BoxKind {
    pub fn is_block_level(self) -> bool {
        matches!(
            self,
            BoxKind::Block
                | BoxKind::AnonBlock
                | BoxKind::AnonTablePart
                | BoxKind::AnonFlexItem
                | BoxKind::AnonGridItem
        )
    }

    pub(crate) fn is_inline_level(self) -> bool {
        matches!(
            self,
            BoxKind::Inline | BoxKind::AnonInline | BoxKind::Text | BoxKind::Replaced
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DisplayKind {
    #[default]
    Block,
    Inline,
    InlineBlock,
    ListItem,
    Table,
    TableRowGroup,
    TableHeaderGroup,
    TableFooterGroup,
    TableRow,
    TableColumn,
    TableColumnGroup,
    TableCaption,
    TableCell,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    None,
}

impl DisplayKind {
    /// Reports whether a box with the display is block-level in its parent.
    pub(crate) fn is_block_level_outer(self) -> bool {
        !matches!(
            self,
            DisplayKind::Inline
                | DisplayKind::InlineBlock
                | DisplayKind::InlineFlex
                | DisplayKind::InlineGrid
        )
    }
}

/// The formatting context that a box makes for its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FormattingContext {
    #[default]
    Block,
    Inline,
    Table,
    Flex,
    Grid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FloatKind {
    #[default]
    None,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PositionKind {
    #[default]
    Static,
    Relative,
    Absolute,
    Fixed,
    /// `position: running(name)`: the box is taken out of the flow for a
    /// page margin box.
    Running,
}

/// The kind of a form control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ControlKind {
    /// Not a control.
    #[default]
    None,
    /// A text field: the text input types, and `<input>` with no type.
    Text,
    Password,
    Checkbox,
    Radio,
    /// `<button>`, and `<input>` of type submit, button or reset.
    Button,
    Textarea,
    Select,
}

/// The attribute of a replaced box that has the markup of an inline
/// `<svg>`. It cannot be an HTML attribute name.
pub(crate) const INLINE_SVG_ATTR: &str = "-inline-svg";

/// The content of a replaced box.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReplacedContent {
    /// The element name (`img`).
    pub tag: String,
    /// The attributes that the layout reads (`src`, `width`, `height`,
    /// `alt`; for a control `type`, `value`, …).
    pub attrs: BTreeMap<String, String>,
    pub control: ControlKind,
    /// The text that a control shows; empty for an image.
    pub text: String,
    /// For an inline `<svg>`: the index of its parent element in the HTML
    /// document, so that the page CSS can reach the SVG content.
    pub host_parent: Option<usize>,
    /// For an inline `<svg>`: its ancestors in the HTML document, the
    /// parent first, as the selectors of the page CSS see them.
    pub host_ancestors: Vec<omnidoc_svg::cascade::HostElement>,
    /// A `src` that is made only when a reader asks for it ([`Self::src`]),
    /// in place of the `src` attribute: a writer that drops images then
    /// does not decode them. Two [`LazySrc`] are equal only when they are the
    /// same one (clones of it), so two `ReplacedContent` (and two `BoxNode`)
    /// with lazy sources that would make the same `src` are not equal.
    pub lazy_src: Option<LazySrc>,
}

impl ReplacedContent {
    /// The `src` attribute, or else the lazy `src`, made now if it was not
    /// made before. `None` with neither, or when the lazy `src` cannot be
    /// made.
    pub fn src(&self) -> Option<&str> {
        match self.attrs.get("src") {
            Some(src) => Some(src),
            None => self.lazy_src.as_ref().and_then(LazySrc::get),
        }
    }

    /// Whether the box has a `src` (an attribute that is not empty, or a
    /// lazy one), without making a lazy one.
    pub fn has_src(&self) -> bool {
        self.attrs.get("src").is_some_and(|s| !s.is_empty()) || self.lazy_src.is_some()
    }
}

/// Makes the `src` of a lazy image; `None` if it cannot be made.
pub type MakeSrc = Box<dyn Fn() -> Option<String> + Send + Sync>;

/// A `src` made on the first [`LazySrc::get`] and then kept. Clones share
/// it. Two are equal when they are the same.
#[derive(Clone)]
pub struct LazySrc(Arc<LazySrcInner>);

struct LazySrcInner {
    make: MakeSrc,
    src: std::sync::OnceLock<Option<String>>,
}

impl LazySrc {
    pub fn new(make: MakeSrc) -> LazySrc {
        LazySrc(Arc::new(LazySrcInner {
            make,
            src: std::sync::OnceLock::new(),
        }))
    }

    /// The `src`, made on the first call.
    pub fn get(&self) -> Option<&str> {
        self.0.src.get_or_init(|| (self.0.make)()).as_deref()
    }

    /// Whether [`LazySrc::get`] has made the `src`.
    pub fn is_made(&self) -> bool {
        self.0.src.get().is_some()
    }
}

impl std::fmt::Debug for LazySrc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LazySrc")
            .field("is_made", &self.is_made())
            .finish()
    }
}

impl PartialEq for LazySrc {
    fn eq(&self, other: &LazySrc) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for LazySrc {}

/// The marker of a list item.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MarkerContent {
    pub text: String,
    /// `list-style-position: outside`.
    pub outside: bool,
}

/// One box. An anonymous box has the default style (each value 0 or empty,
/// and the identity transform), but an anonymous inline, which has the
/// style of the inline that was split.
#[derive(Debug, Clone, Default)]
pub struct BoxNode {
    pub kind: BoxKind,
    pub style: Arc<ComputedStyle>,
    pub children: Vec<BoxNode>,
    /// The text of a text box.
    pub text: String,
    pub replaced: Option<Box<ReplacedContent>>,
    pub display: DisplayKind,
    pub formatting: FormattingContext,
    pub float: FloatKind,
    pub position: PositionKind,
    pub running_name: String,
    /// `colspan` of a cell, or `span` of a column; 1 at least.
    pub col_span: i64,
    pub row_span: i64,
    pub marker: Option<MarkerContent>,
    /// The role of the element for a text or Markdown conversion (`p`,
    /// `em`, `h2`); empty for none.
    pub sem_tag: &'static str,
    /// The level of a heading, 1 to 6; `None` for a box that is not a
    /// heading. Read it with [`BoxNode::heading_level`].
    pub heading_lvl: Option<u8>,
    /// The `href` of a link.
    pub href: String,
    /// The box of an HTML `body` element, whose background the canvas can
    /// take (CSS Backgrounds 3 §2.11.2).
    pub is_body: bool,
    /// The body of a footnote whose call is this box (an atomic inline in
    /// a line). A paged layout puts the body at the foot of the page that
    /// holds this box ([`crate::PagedConfig::footnotes`]); the box itself
    /// is laid out as it is, in the flow.
    pub footnote: Option<Arc<BoxNode>>,
}

impl BoxNode {
    /// The level of a heading, 1 to 6; a level outside is not a heading.
    pub fn heading_level(&self) -> Option<u8> {
        self.heading_lvl.filter(|l| (1..=6).contains(l))
    }

    /// Reports whether the box is block-level in its parent: an
    /// inline-block, inline-flex and inline-grid box is not.
    pub(crate) fn is_block_level_outer(&self) -> bool {
        if matches!(
            self.display,
            DisplayKind::InlineBlock | DisplayKind::InlineFlex | DisplayKind::InlineGrid
        ) {
            return false;
        }
        if self.kind == BoxKind::Replaced {
            return self.display.is_block_level_outer();
        }
        self.kind.is_block_level()
    }

    pub(crate) fn is_whitespace_text(&self) -> bool {
        self.kind == BoxKind::Text && crate::anon::is_all_whitespace(&self.text)
    }
}
