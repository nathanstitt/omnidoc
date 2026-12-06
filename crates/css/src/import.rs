//! `@import` rules and the URLs of a stylesheet (CSS Cascade 4 §2.1, CSS
//! Values 4 §4.5.1).

use crate::media::{media_from_prelude, Media};
use crate::parse::{Declaration, Stylesheet};
use crate::token::{serialize_string, TokenKind, Tokenizer};

/// One `@import` rule: the URL of the sheet and the media type of its rules.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Import {
    pub url: String,
    pub media: Media,
}

/// The `@import` rule of the text after `@import`: a string or a `url()`,
/// then a media query list. `None` if there is no URL.
pub(crate) fn parse_import(rest: &str) -> Option<Import> {
    let mut tz = Tokenizer::new(rest);
    let mut tok = tz.next();
    while tok.kind == TokenKind::Whitespace {
        tok = tz.next();
    }
    let url = match tok.kind {
        TokenKind::String | TokenKind::Url => tok.value.into_owned(),
        TokenKind::Ident if tok.value.eq_ignore_ascii_case("url") => {
            let (url, end) = quoted_url_arg(&tz)?;
            tz.pos = end;
            url
        }
        _ => return None,
    };
    Some(Import {
        url,
        media: media_from_prelude(&rest[tz.pos..]),
    })
}

/// The string of `("x")` after the name `url`, and the end of the `)`.
fn quoted_url_arg(after_name: &Tokenizer) -> Option<(String, usize)> {
    let mut tz = *after_name;
    if tz.next().kind != TokenKind::LParen {
        return None;
    }
    let mut tok = tz.next();
    while tok.kind == TokenKind::Whitespace {
        tok = tz.next();
    }
    if tok.kind != TokenKind::String {
        return None;
    }
    let url = tok.value.into_owned();
    let mut tok = tz.next();
    while tok.kind == TokenKind::Whitespace {
        tok = tz.next();
    }
    (tok.kind == TokenKind::RParen).then_some((url, tz.pos))
}

/// The value with each URL `u` of a `url()` replaced by `f(u)`.
pub(crate) fn map_value_urls(value: &str, f: &dyn Fn(&str) -> String) -> String {
    let mut tz = Tokenizer::new(value);
    let mut out = String::with_capacity(value.len());
    loop {
        let from = tz.pos;
        let tok = tz.next();
        match tok.kind {
            TokenKind::Eof => return out,
            TokenKind::Url => {
                out.push_str(&value[from..tz.start]);
                out.push_str("url(");
                out.push_str(&serialize_string(&f(&tok.value)));
                out.push(')');
            }
            TokenKind::Ident if tok.value.eq_ignore_ascii_case("url") => {
                out.push_str(&value[from..tz.pos]);
                if let Some((url, end)) = quoted_url_arg(&tz) {
                    out.push('(');
                    out.push_str(&serialize_string(&f(&url)));
                    out.push(')');
                    tz.pos = end;
                }
            }
            _ => out.push_str(&value[from..tz.pos]),
        }
    }
}

fn map_decls(decls: &mut [Declaration], f: &dyn Fn(&str) -> String) {
    for d in decls {
        if d.value.to_ascii_lowercase().contains("url(") {
            d.value = map_value_urls(&d.value, f);
        }
    }
}

impl Stylesheet {
    /// Replaces each URL `u` of the sheet (in a declaration, an
    /// `@font-face` source and an `@import`) with `f(u)`. A caller uses it to
    /// resolve the URLs of a linked sheet against the URL of the sheet,
    /// not of the document (CSS Values 4 §4.5.1).
    pub fn map_urls(&mut self, f: &dyn Fn(&str) -> String) {
        for r in &mut self.rules {
            map_decls(&mut r.declarations, f);
        }
        for p in &mut self.pages {
            map_decls(&mut p.decls, f);
            for m in &mut p.margin {
                map_decls(&mut m.decls, f);
            }
        }
        for s in self
            .font_faces
            .iter_mut()
            .flat_map(|face| &mut face.sources)
        {
            if !s.url.is_empty() {
                s.url = f(&s.url);
            }
        }
        for i in &mut self.imports {
            i.url = f(&i.url);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_preludes() {
        let imp = |url: &str, media| {
            Some(Import {
                url: url.to_string(),
                media,
            })
        };
        assert_eq!(parse_import(" \"a.css\""), imp("a.css", Media::All));
        assert_eq!(
            parse_import(" url(b.css) print"),
            imp("b.css", Media::Print)
        );
        assert_eq!(
            parse_import(" URL( 'c.css' ) screen"),
            imp("c.css", Media::Screen)
        );
        assert_eq!(parse_import(" bogus"), None);
        assert_eq!(parse_import(" url(\"a\" x)"), None);
    }

    #[test]
    fn value_urls() {
        let f = |u: &str| format!("css/{u}");
        assert_eq!(
            map_value_urls("url(a.png) no-repeat, URL( \"b.png\" )", &f),
            "url(\"css/a.png\") no-repeat, URL(\"css/b.png\")"
        );
        assert_eq!(map_value_urls("red", &f), "red");
    }
}
