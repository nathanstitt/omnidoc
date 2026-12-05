use std::sync::Arc;

use crate::error::{malformed, Error};
use crate::lexer::{is_delimiter, is_whitespace, TokenKind};
use crate::object::{Dict, Name, Object};
use crate::parser::ObjParser;

/// One item of a content stream.
#[derive(Debug, Clone, PartialEq)]
pub enum ContentItem {
    Operand(Object),
    /// An operator name. `true`, `false` and `null` are operands.
    Operator(String),
}

/// Tokenizes a content stream into operands and operators. It uses the object
/// grammar (numbers, strings, names, arrays, inline dictionaries) and gives
/// each other bare word as an operator.
#[derive(Debug, Clone)]
pub struct ContentScanner<'a> {
    p: ObjParser<'a>,
}

impl<'a> ContentScanner<'a> {
    pub fn new(src: &'a [u8]) -> Self {
        ContentScanner {
            p: ObjParser::new(src),
        }
    }

    /// The next item, or `None` at the end of the stream.
    ///
    /// A delimiter that is not expected (`]`, `>>`) is skipped.
    pub fn next_item(&mut self) -> Result<Option<ContentItem>, Error> {
        loop {
            let t = self.p.take()?;
            let operand = match t.kind {
                TokenKind::Eof => return Ok(None),
                // A content stream has no indirect references, so an integer
                // is a number (no "N G R" lookahead).
                TokenKind::Integer => Object::Integer(t.int()),
                TokenKind::Real => Object::Real(t.num),
                TokenKind::String => Object::String(t.val.into_owned()),
                TokenKind::Name => Object::Name(Name(t.val.into_owned())),
                TokenKind::ArrayOpen => self.p.parse_array()?,
                TokenKind::DictOpen => self.p.parse_dict_or_stream()?,
                TokenKind::Keyword => match &*t.val {
                    b"true" => Object::Boolean(true),
                    b"false" => Object::Boolean(false),
                    b"null" => Object::Null,
                    op => {
                        return Ok(Some(ContentItem::Operator(
                            String::from_utf8_lossy(op).into_owned(),
                        )))
                    }
                },
                TokenKind::ArrayClose | TokenKind::DictClose => continue,
            };
            return Ok(Some(ContentItem::Operand(operand)));
        }
    }

    /// Parses an inline image after `next_item` gave the `BI` operator: the
    /// key/value pairs to the `ID` keyword, then the raw sample bytes to the
    /// `EI` delimiter. The scanner continues after `EI`.
    ///
    /// The keys are as written (abbreviated: `/W`, `/H`, `/CS`, `/F`, ...).
    /// The data is the encoded bytes.
    pub fn read_inline_image(&mut self) -> Result<(Arc<Dict>, &'a [u8]), Error> {
        let mut dict = Dict::new();
        loop {
            let t = self.p.take()?;
            match t.kind {
                TokenKind::Eof => return malformed("inline image: missing ID"),
                TokenKind::Keyword if &*t.val == b"ID" => {
                    let data = self.read_inline_data()?;
                    return Ok((Arc::new(dict), data));
                }
                TokenKind::Keyword => {
                    return malformed(format!(
                        "inline image: unexpected keyword {:?} before ID",
                        String::from_utf8_lossy(&t.val)
                    ));
                }
                TokenKind::Name => {
                    let val = self.p.parse_object()?;
                    dict.insert(Name(t.val.into_owned()), val);
                }
                other => {
                    return malformed(format!(
                        "inline image: expected key name, got token {other:?}"
                    ))
                }
            }
        }
    }

    /// The bytes from one whitespace byte after `ID` to the `EI` delimiter.
    /// The data is binary, so `EI` counts only with whitespace before it and
    /// whitespace, a delimiter or the end of the stream after it.
    fn read_inline_data(&mut self) -> Result<&'a [u8], Error> {
        let src = self.p.lex.src;
        let mut pos = self.p.lex.pos;
        if src.get(pos).copied().is_some_and(is_whitespace) {
            pos += 1;
        }
        let start = pos;
        while pos < src.len() {
            if src[pos..].starts_with(b"EI")
                && pos > start
                && is_whitespace(src[pos - 1])
                && src
                    .get(pos + 2)
                    .is_none_or(|&b| is_whitespace(b) || is_delimiter(b))
            {
                self.p.lex.pos = pos + 2;
                // The whitespace before EI is not part of the data.
                return Ok(&src[start..pos - 1]);
            }
            pos += 1;
        }
        malformed("inline image: missing EI")
    }
}

/// The items of the stream, as [`ContentScanner::next_item`] gives them.
impl Iterator for ContentScanner<'_> {
    type Item = Result<ContentItem, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_item().transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(src: &[u8]) -> Vec<ContentItem> {
        let mut s = ContentScanner::new(src);
        std::iter::from_fn(|| s.next_item().unwrap()).collect()
    }

    #[test]
    fn operands_and_operators() {
        use ContentItem::{Operand, Operator};
        assert_eq!(
            items(b"1 0 0 RG ] /F1 12.5 Tf true >> BT"),
            [
                Operand(Object::Integer(1)),
                Operand(Object::Integer(0)),
                Operand(Object::Integer(0)),
                Operator("RG".into()),
                Operand(Object::Name("F1".into())),
                Operand(Object::Real(12.5)),
                Operator("Tf".into()),
                Operand(Object::Boolean(true)),
                Operator("BT".into()),
            ]
        );
    }

    #[test]
    fn inline_image() {
        let mut s = ContentScanner::new(b"BI /W 2 /H 1 ID \x00EI\xFF EI Q");
        assert_eq!(
            s.next_item().unwrap(),
            Some(ContentItem::Operator("BI".into()))
        );
        let (dict, data) = s.read_inline_image().unwrap();
        assert_eq!(dict.get("W"), Some(&Object::Integer(2)));
        assert_eq!(
            data, b"\x00EI\xFF",
            "an EI in the samples does not end the image"
        );
        assert_eq!(
            s.next_item().unwrap(),
            Some(ContentItem::Operator("Q".into()))
        );
        assert!(ContentScanner::new(b"/W 2 ID abc")
            .read_inline_image()
            .is_err());
        assert!(ContentScanner::new(b"/W 2").read_inline_image().is_err());
    }
}
