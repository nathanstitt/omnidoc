//! The escape of text and attribute values in XML and HTML output: one
//! implementation, with the rules of each writer as a constant of
//! [`Escape`].
//!
//! Each rule set escapes `&`, `<` and `>`. They differ in `"`, `'` and
//! carriage return, and in what they do with a character that XML 1.0
//! does not allow. The writers keep the rules they had, so that no output
//! changes.

/// A character that XML 1.0 allows (the production `Char`). A writer that
/// writes another character makes a part that a consumer cannot read (rule
/// `xml-chars`, `docs/port/PORTING.md`).
pub fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)
}

/// What an escape does with a character that XML 1.0 does not allow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Invalid {
    /// The character is written (HTML, and the text of a caller that
    /// cannot hold one).
    Keep,
    /// The character is removed.
    Drop,
    /// The character becomes U+FFFD.
    Replace,
}

/// The rules of an escape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Escape {
    /// The reference for `"`; `None` keeps it.
    quot: Option<&'static str>,
    /// The reference for `'`; `None` keeps it.
    apos: Option<&'static str>,
    /// The reference for a carriage return; `None` keeps it.
    cr: Option<&'static str>,
    invalid: Invalid,
}

impl Escape {
    /// XML character data. A character reference preserves a carriage
    /// return through XML 1.0 line-end normalization.
    pub(crate) const XML_TEXT: Escape = Escape {
        quot: None,
        apos: None,
        cr: Some("&#13;"),
        invalid: Invalid::Drop,
    };

    /// An OOXML or EPUB attribute value in double quotes. The writers
    /// escape `"` as `&quot;` and keep literal carriage returns.
    pub(crate) const XML_ATTR: Escape = Escape {
        quot: Some("&quot;"),
        cr: None,
        ..Escape::XML_TEXT
    };

    /// [`Escape::XML_ATTR`] and `'` as `&apos;`, for text and attribute
    /// values. The SVG writer.
    pub const XML_QUOTES: Escape = Escape {
        apos: Some("&apos;"),
        ..Escape::XML_ATTR
    };

    /// The serializer of [`crate::dom`]: [`Escape::XML_QUOTES`], but a
    /// character that XML does not allow becomes U+FFFD.
    pub(crate) const DOM: Escape = Escape {
        invalid: Invalid::Replace,
        ..Escape::XML_QUOTES
    };

    pub(crate) const DOM_TEXT: Escape = Escape {
        cr: Self::XML_TEXT.cr,
        ..Self::DOM
    };

    /// Markup text: `&`, `<`, `>`, and each other character is kept. The
    /// HTML writer and the HTML that the readers build.
    pub const MARKUP_TEXT: Escape = Escape {
        quot: None,
        apos: None,
        cr: None,
        invalid: Invalid::Keep,
    };

    /// A markup attribute value in double quotes: [`Escape::MARKUP_TEXT`]
    /// and `"` as `&quot;`. The HTML writer.
    pub const MARKUP_ATTR: Escape = Escape {
        quot: Some("&quot;"),
        ..Escape::MARKUP_TEXT
    };

    /// HTML text and attribute values in either quote: `&`, `'` as
    /// `&#39;`, `<`, `>`, `"` as `&#34;`.
    pub const HTML: Escape = Escape {
        quot: Some("&#34;"),
        apos: Some("&#39;"),
        ..Escape::MARKUP_TEXT
    };

    /// The HTML serializer (x/net/html `escape`): [`Escape::HTML`] and a
    /// carriage return as `&#13;`.
    pub const HTML_SERIALIZE: Escape = Escape {
        cr: Some("&#13;"),
        ..Escape::HTML
    };

    /// The reference that replaces `c`, if any.
    fn reference(&self, c: char) -> Option<&'static str> {
        match c {
            '&' => Some("&amp;"),
            '<' => Some("&lt;"),
            '>' => Some("&gt;"),
            '"' => self.quot,
            '\'' => self.apos,
            '\r' => self.cr,
            _ => None,
        }
    }

    /// Appends `s`, escaped, to `out`.
    pub fn escape_into(&self, out: &mut String, s: &str) {
        for c in s.chars() {
            if let Some(r) = self.reference(c) {
                out.push_str(r);
            } else if self.invalid == Invalid::Keep || is_xml_char(c) {
                out.push(c);
            } else if self.invalid == Invalid::Replace {
                out.push('\u{FFFD}');
            }
        }
    }

    /// `s`, escaped.
    pub fn escape(&self, s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        self.escape_into(&mut out, s);
        out
    }

    /// Appends the bytes `s`, escaped, to `out`. The bytes need not be
    /// UTF-8: each byte past ASCII is copied. Of the characters that XML
    /// does not allow, only the ASCII controls are seen.
    pub fn escape_bytes_into(&self, out: &mut Vec<u8>, s: &[u8]) {
        for &b in s {
            let c = char::from(b);
            if let Some(r) = self.reference(c) {
                out.extend_from_slice(r.as_bytes());
            } else if !b.is_ascii() || self.invalid == Invalid::Keep || is_xml_char(c) {
                out.push(b);
            } else if self.invalid == Invalid::Replace {
                out.extend_from_slice("\u{FFFD}".as_bytes());
            }
        }
    }

    /// The bytes `s`, escaped (see [`Escape::escape_bytes_into`]).
    pub fn escape_bytes(&self, s: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(s.len());
        self.escape_bytes_into(&mut out, s);
        out
    }
}

/// XML character data ([`Escape::XML_TEXT`]).
pub fn text(s: &str) -> String {
    Escape::XML_TEXT.escape(s)
}

/// An XML attribute value in double quotes ([`Escape::XML_ATTR`]).
pub fn attr(s: &str) -> String {
    Escape::XML_ATTR.escape(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INPUT: &str = "a&b<c>d\"e'f\rg\u{1}h\u{FFFE}i\té";

    #[test]
    fn rules() {
        let cases = [
            (Escape::XML_TEXT, "a&amp;b&lt;c&gt;d\"e'f&#13;ghi\té"),
            (Escape::XML_ATTR, "a&amp;b&lt;c&gt;d&quot;e'f\rghi\té"),
            (
                Escape::XML_QUOTES,
                "a&amp;b&lt;c&gt;d&quot;e&apos;f\rghi\té",
            ),
            (
                Escape::DOM,
                "a&amp;b&lt;c&gt;d&quot;e&apos;f\rg\u{FFFD}h\u{FFFD}i\té",
            ),
            (
                Escape::MARKUP_TEXT,
                "a&amp;b&lt;c&gt;d\"e'f\rg\u{1}h\u{FFFE}i\té",
            ),
            (
                Escape::MARKUP_ATTR,
                "a&amp;b&lt;c&gt;d&quot;e'f\rg\u{1}h\u{FFFE}i\té",
            ),
            (
                Escape::HTML,
                "a&amp;b&lt;c&gt;d&#34;e&#39;f\rg\u{1}h\u{FFFE}i\té",
            ),
            (
                Escape::HTML_SERIALIZE,
                "a&amp;b&lt;c&gt;d&#34;e&#39;f&#13;g\u{1}h\u{FFFE}i\té",
            ),
        ];
        for (rules, want) in cases {
            assert_eq!(rules.escape(INPUT), want, "{rules:?}");
        }
        assert_eq!(text("<\u{0}"), "&lt;");
        assert_eq!(attr("\"\u{B}"), "&quot;");
    }

    #[test]
    fn bytes() {
        // Bytes that are not UTF-8 pass through.
        let s = b"<\xff&\"\x01\xe9";
        assert_eq!(Escape::HTML.escape_bytes(s), b"&lt;\xff&amp;&#34;\x01\xe9");
        assert_eq!(
            Escape::MARKUP_TEXT.escape_bytes(s),
            b"&lt;\xff&amp;\"\x01\xe9"
        );
        assert_eq!(Escape::XML_TEXT.escape_bytes(s), b"&lt;\xff&amp;\"\xe9");
        assert_eq!(Escape::DOM.escape_bytes(b"\x01"), "\u{FFFD}".as_bytes());
        // A UTF-8 text gives the same bytes as its string escape.
        for rules in [
            Escape::HTML_SERIALIZE,
            Escape::MARKUP_ATTR,
            Escape::XML_ATTR,
        ] {
            let mut out = Vec::new();
            rules.escape_bytes_into(&mut out, "é<\u{1}".as_bytes());
            assert_eq!(out, rules.escape("é<\u{1}").into_bytes(), "{rules:?}");
        }
    }
}
