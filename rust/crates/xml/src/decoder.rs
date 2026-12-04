//! The tokens as Go `xml.Decoder.Token` gives them, for the readers that
//! stream a part: a clean end of the input at depth 0 is `None` (Go
//! `io.EOF`), the end of the input in an element is the error
//! `unexpected EOF`, an `<?xml?>` declaration of another version than 1.0
//! or another encoding than UTF-8 is an error, and an error stays.

use crate::dom::{Token, Tokenizer, XmlError};

pub struct Decoder<'a> {
    tokens: Tokenizer<'a>,
    depth: usize,
    err: Option<XmlError>,
}

impl<'a> Decoder<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Decoder {
            tokens: Tokenizer::new(data),
            depth: 0,
            err: None,
        }
    }

    /// The next token, `None` at the end of the input.
    pub fn token(&mut self) -> Result<Option<Token>, XmlError> {
        if let Some(e) = &self.err {
            return Err(e.clone());
        }
        let next = self.next_checked();
        if let Err(e) = &next {
            self.err = Some(e.clone());
        }
        next
    }

    fn next_checked(&mut self) -> Result<Option<Token>, XmlError> {
        let Some(token) = self.tokens.next() else {
            if self.depth > 0 {
                return Err(XmlError("unexpected EOF".into()));
            }
            return Ok(None);
        };
        let token = token?;
        match &token {
            Token::Start { .. } => self.depth += 1,
            Token::End { local, .. } => {
                if self.depth == 0 {
                    return Err(XmlError(format!("unexpected end element </{local}>")));
                }
                self.depth -= 1;
            }
            Token::ProcInst { target, inst } if target == "xml" => check_xml_decl(inst)?,
            _ => {}
        }
        Ok(Some(token))
    }
}

/// Go `procInst`: the value of `param="…"` (or `'…'`) in the content of
/// an `<?xml …?>` declaration, or "".
fn proc_inst<'a>(param: &str, s: &'a str) -> &'a str {
    let param = format!("{param}=");
    let lenp = param.len();
    let mut i = 0;
    let mut sep = None;
    while i < s.len() {
        let sub = &s[i..];
        let Some(k) = sub.find(&param) else {
            return "";
        };
        if lenp + k >= sub.len() {
            return "";
        }
        i += lenp + k + 1;
        let c = sub.as_bytes()[lenp + k];
        if c == b'\'' || c == b'"' {
            sep = Some(c);
            break;
        }
    }
    let Some(sep) = sep else {
        return "";
    };
    match s
        .get(i..)
        .and_then(|rest| rest.bytes().position(|b| b == sep))
    {
        Some(j) => &s[i..i + j],
        None => "",
    }
}

/// The checks of Go `rawToken` on an `<?xml?>` declaration (a decoder with
/// no `CharsetReader`).
pub(crate) fn check_xml_decl(inst: &str) -> Result<(), XmlError> {
    let ver = proc_inst("version", inst);
    if !ver.is_empty() && ver != "1.0" {
        return Err(XmlError(format!(
            "xml: unsupported version {ver:?}; only version 1.0 is supported"
        )));
    }
    let enc = proc_inst("encoding", inst);
    if !enc.is_empty() && !enc.eq_ignore_ascii_case("utf-8") {
        return Err(XmlError(format!(
            "xml: encoding {enc:?} declared but Decoder.CharsetReader is nil"
        )));
    }
    Ok(())
}
