//! `data:` URLs (RFC 2397). Port of the data URL code of Go `http.go`,
//! with the parts of Go `net/url` that decide what such a URL means.

use crate::{LoadError, Resource};

fn not_found(what: &str) -> LoadError {
    LoadError::NotFound(what.to_string())
}

/// Decodes a `data:` URL: `data:[<media type>][;base64],<data>`. With no
/// media type the type is `text/plain;charset=US-ASCII`.
///
/// As in Go, the URL is parsed as a URL first: a control character makes it
/// invalid, and the data stops at the first `?` or `#`.
pub fn load_data_url(raw_url: &str) -> Result<Resource, LoadError> {
    let opaque = data_opaque(raw_url)
        .ok_or_else(|| LoadError::NotFound(format!("{raw_url:?}: not a data URI")))?;
    let (meta, payload) = opaque
        .split_once(',')
        .ok_or_else(|| not_found("data URI: missing comma"))?;
    let (media_type, is_base64) = match meta.rfind(";base64") {
        Some(i) => (&meta[..i], true),
        None => (meta, false),
    };
    let content_type = if media_type.is_empty() {
        "text/plain;charset=US-ASCII"
    } else {
        media_type
    }
    .to_string();
    let data = if is_base64 {
        decode_base64(payload.as_bytes()).ok_or_else(|| not_found("data URI base64"))?
    } else {
        percent_decode(payload).ok_or_else(|| not_found("data URI payload"))?
    };
    Ok(Resource { data, content_type })
}

/// The opaque part of a `data:` URL, as Go `url.Parse` gives it: the text
/// after the scheme, up to the first `?` and the first `#`. `None` if the
/// text is not a URL with the scheme `data`.
fn data_opaque(raw: &str) -> Option<&str> {
    if raw.bytes().any(|c| c < 0x20 || c == 0x7F) {
        return None;
    }
    let (url, fragment) = raw.split_once('#').map_or((raw, ""), |(u, f)| (u, f));
    // The fragment must have valid percent escapes.
    percent_decode(fragment)?;
    let colon = url.find(':')?;
    let scheme = &url[..colon];
    let valid_scheme = scheme.bytes().enumerate().all(|(i, c)| {
        c.is_ascii_alphabetic()
            || (i > 0 && (c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.')))
    });
    if scheme.is_empty() || !valid_scheme || !scheme.eq_ignore_ascii_case("data") {
        return None;
    }
    let rest = &url[colon + 1..];
    let rest = rest.split_once('?').map_or(rest, |(before, _)| before);
    // A path that starts with `/` is not opaque: Go then has no data.
    Some(if rest.starts_with('/') { "" } else { rest })
}

/// Decodes `%XX` escapes. `None` for an escape that is not valid.
fn percent_decode(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = |c: u8| char::from(c).to_digit(16).map(|d| d as u8);
            out.push(hex(*b.get(i + 1)?)? << 4 | hex(*b.get(i + 2)?)?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Some(out)
}

/// Standard base64 with padding, as Go `base64.StdEncoding` decodes it:
/// the padding is required and the text ends after it; bits that are not
/// used in the last character can have any value.
fn decode_base64(src: &[u8]) -> Option<Vec<u8>> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let mut out = Vec::with_capacity(src.len() / 4 * 3);
    let mut quanta = src.chunks(4).peekable();
    while let Some(q) = quanta.next() {
        let last = quanta.peek().is_none();
        // The count of data characters of the quantum: 4, or 2 or 3 before
        // the padding of the last quantum.
        let data_len = match q {
            [_, _, b'=', b'='] if last => 2,
            [_, _, _, b'='] if last => 3,
            [_, _, _, _] => 4,
            _ => return None,
        };
        let mut bits = 0u32;
        for &c in &q[..data_len] {
            bits = bits << 6 | u32::from(value(c)?);
        }
        bits <<= 6 * (4 - data_len);
        out.extend_from_slice(&bits.to_be_bytes()[1..data_len]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestHTTPLoaderDataURI*.
    #[test]
    fn data_urls() {
        let r = load_data_url("data:text/plain;base64,aGVsbG8=").unwrap();
        assert_eq!(
            (r.data.as_slice(), r.content_type.as_str()),
            (&b"hello"[..], "text/plain")
        );
        let r = load_data_url("data:,a%20b").unwrap();
        assert_eq!(
            (r.data.as_slice(), r.content_type.as_str()),
            (&b"a b"[..], "text/plain;charset=US-ASCII")
        );
        assert_eq!(load_data_url("DATA:image/png,").unwrap().data, b"");
        // The data stops at `#` and at `?`.
        assert_eq!(
            load_data_url("data:,<a fill='#f00'/>").unwrap().data,
            b"<a fill='"
        );
        for bad in [
            "data:text/plain",
            "data:;base64,aGVsbG8",
            "data:;base64,a",
            "data:,%zz",
            "http://x/,y",
            "data:,a\nb",
            "",
            "data:/x,y",
        ] {
            assert!(load_data_url(bad).unwrap_err().is_not_found(), "{bad}");
        }
        // The bits of `P` that are not used are not zero; that is accepted.
        assert_eq!(decode_base64(b"aGVsbP=="), Some(b"hell".to_vec()));
        assert_eq!(decode_base64(b"aGVsbA=="), Some(b"hell".to_vec()));
        assert_eq!(
            (
                decode_base64(b"ab=c"),
                decode_base64(b"ab==cdef"),
                decode_base64(b"=")
            ),
            (None, None, None)
        );
    }
}
