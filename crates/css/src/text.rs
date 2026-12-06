//! The string type of a computed style.

use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

/// A string of a computed style. A style is copied for each element, and most
/// of its strings are keywords, so a keyword is a static string and other
/// text is shared: a copy never allocates.
#[derive(Clone)]
pub enum Text {
    Static(&'static str),
    Shared(Arc<str>),
}

impl Text {
    pub const EMPTY: Text = Text::Static("");

    pub fn as_str(&self) -> &str {
        match self {
            Text::Static(s) => s,
            Text::Shared(s) => s,
        }
    }
}

impl Default for Text {
    fn default() -> Self {
        Text::EMPTY
    }
}

impl Deref for Text {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Text) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for Text {}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<&'static str> for Text {
    fn from(s: &'static str) -> Text {
        Text::Static(s)
    }
}

impl From<String> for Text {
    fn from(s: String) -> Text {
        if s.is_empty() {
            Text::EMPTY
        } else {
            Text::Shared(s.into())
        }
    }
}

/// Text that is not a static keyword.
pub(crate) fn shared(s: &str) -> Text {
    if s.is_empty() {
        Text::EMPTY
    } else {
        Text::Shared(s.into())
    }
}

/// `value` as a static string if it is one of `keywords`, which are in
/// lower case: a keyword is ASCII case-insensitive (CSS Values 4 §2.2), so
/// `BLOCK` gives `block`.
pub(crate) fn keyword(value: &str, keywords: &[&'static str]) -> Option<Text> {
    keywords
        .iter()
        .find(|k| k.eq_ignore_ascii_case(value))
        .map(|k| Text::Static(k))
}
