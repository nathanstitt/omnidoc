//! The tokens of Go `xml.Decoder.Token` with the namespace prefixes
//! resolved, and Go `Decoder.Skip`, for the readers that match an element
//! by its namespace URI (WordprocessingML).
//!
//! Go `translate`: the prefix of an element or an attribute is replaced
//! by the URI it is bound to; an element with no prefix takes the default
//! namespace; an attribute with no prefix has no namespace; `xml` is the
//! XML namespace; `xmlns` attributes and unbound prefixes are kept as they
//! are.

use std::collections::HashMap;

use crate::decoder::Decoder;
use crate::dom::{Token, XmlError};

const XML_URL: &str = "http://www.w3.org/XML/1998/namespace";

/// A resolved name: `space` is the namespace URI (or an unbound prefix).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Name {
    pub space: String,
    pub local: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NsAttr {
    pub name: Name,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartElement {
    pub name: Name,
    pub attrs: Vec<NsAttr>,
}

impl StartElement {
    /// The value of the first attribute with the local name and one of the
    /// namespaces (`""` for an attribute with no prefix).
    pub fn attr_in(&self, local: &str, spaces: &[&str]) -> Option<&str> {
        self.attrs
            .iter()
            .find(|a| a.name.local == local && spaces.contains(&a.name.space.as_str()))
            .map(|a| a.value.as_str())
    }

    /// The value of the first attribute with the local name, in any
    /// namespace.
    pub fn attr_any(&self, local: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|a| a.name.local == local)
            .map(|a| a.value.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NsToken {
    Start(StartElement),
    End(Name),
    /// Character data (CDATA too).
    Text(String),
    /// A comment, a processing instruction or a directive.
    Other,
}

pub struct NsDecoder<'a> {
    dec: Decoder<'a>,
    /// The prefix bindings in force; the default namespace is the prefix "".
    ns: HashMap<String, String>,
    /// For each open element, the bindings that it replaced.
    saved: Vec<Vec<(String, Option<String>)>>,
}

impl<'a> NsDecoder<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        NsDecoder {
            dec: Decoder::new(data),
            ns: HashMap::new(),
            saved: Vec::new(),
        }
    }

    /// The next token; `Ok(None)` at a clean end of the input (Go `io.EOF`).
    pub fn token(&mut self) -> Result<Option<NsToken>, XmlError> {
        let Some(token) = self.dec.token()? else {
            return Ok(None);
        };
        Ok(Some(match token {
            Token::Start {
                space,
                local,
                attrs,
            } => {
                let mut replaced = Vec::new();
                for a in &attrs {
                    let prefix = if a.space == "xmlns" {
                        a.key.as_str()
                    } else if a.space.is_empty() && a.key == "xmlns" {
                        ""
                    } else {
                        continue;
                    };
                    let old = self.ns.insert(prefix.to_string(), a.value.clone());
                    replaced.push((prefix.to_string(), old));
                }
                self.saved.push(replaced);
                let name = self.translate(space, local, true);
                let attrs = attrs
                    .into_iter()
                    .map(|a| NsAttr {
                        name: self.translate(a.space, a.key, false),
                        value: a.value,
                    })
                    .collect();
                NsToken::Start(StartElement { name, attrs })
            }
            Token::End { space, local } => {
                let name = self.translate(space, local, true);
                if let Some(replaced) = self.saved.pop() {
                    for (prefix, old) in replaced.into_iter().rev() {
                        match old {
                            Some(v) => self.ns.insert(prefix, v),
                            None => self.ns.remove(&prefix),
                        };
                    }
                }
                NsToken::End(name)
            }
            Token::Text { data, .. } => NsToken::Text(data),
            Token::Comment(_) | Token::ProcInst { .. } | Token::Directive(_) => NsToken::Other,
        }))
    }

    /// The next token; the end of the input is the error `EOF` (the readers
    /// that call this are in an element, where Go gives an error).
    pub fn next_token(&mut self) -> Result<NsToken, XmlError> {
        self.token()?.ok_or_else(|| XmlError("EOF".into()))
    }

    /// Go `Decoder.Skip`: the tokens up to the end of the element whose
    /// start was read last.
    pub fn skip(&mut self) -> Result<(), XmlError> {
        let mut depth = 0usize;
        loop {
            match self.next_token()? {
                NsToken::Start(_) => depth += 1,
                NsToken::End(_) if depth == 0 => return Ok(()),
                NsToken::End(_) => depth -= 1,
                _ => {}
            }
        }
    }

    fn translate(&self, space: String, local: String, element: bool) -> Name {
        let space = if space == "xmlns" || (space.is_empty() && (!element || local == "xmlns")) {
            space
        } else if space == "xml" {
            XML_URL.to_string()
        } else if let Some(uri) = self.ns.get(&space) {
            uri.clone()
        } else {
            space
        };
        Name { space, local }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Start = (String, String, Vec<(String, String)>);

    fn starts(xml: &str) -> Vec<Start> {
        let mut d = NsDecoder::new(xml.as_bytes());
        let mut out = Vec::new();
        while let Some(t) = d.token().unwrap() {
            if let NsToken::Start(s) = t {
                let attrs = s
                    .attrs
                    .iter()
                    .map(|a| (a.name.space.clone(), a.name.local.clone()))
                    .collect();
                out.push((s.name.space, s.name.local, attrs));
            }
        }
        out
    }

    #[test]
    fn prefixes_resolve_in_scope() {
        let got = starts(
            r#"<a xmlns="D" xmlns:p="P"><p:b p:x="1" y="2" xml:space="preserve"/><c xmlns:p="Q"><p:d/></c><p:e/><q:f/></a>"#,
        );
        let names: Vec<_> = got.iter().map(|(s, l, _)| format!("{s}|{l}")).collect();
        assert_eq!(names, ["D|a", "P|b", "D|c", "Q|d", "P|e", "q|f"]);
        assert_eq!(
            got[0].2,
            [
                ("".to_string(), "xmlns".to_string()),
                ("xmlns".to_string(), "p".to_string())
            ]
        );
        assert_eq!(
            got[1].2,
            [
                ("P".to_string(), "x".to_string()),
                (String::new(), "y".to_string()),
                (XML_URL.to_string(), "space".to_string())
            ]
        );
    }

    #[test]
    fn skip_reads_to_the_end() {
        let mut d = NsDecoder::new(b"<a><b><c/>t</b><d/></a>");
        d.next_token().unwrap();
        d.next_token().unwrap();
        d.skip().unwrap();
        assert!(matches!(d.next_token().unwrap(), NsToken::Start(s) if s.name.local == "d"));
        let mut d = NsDecoder::new(b"<a><b>");
        d.next_token().unwrap();
        assert!(d.skip().is_err());
    }
}
