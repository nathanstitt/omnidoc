//! RFC 3986 URLs as the loaders read them: [`parse`], reference resolution
//! ([`Url::resolve_reference`]), the text of a URL (its `Display`), the
//! escaped path, and the user information. The parser keeps the parts as
//! they are written (no WHATWG normalization: the `url` crate resolves and
//! writes URLs by other rules).
//!
//! A decoded part (`path`, `fragment`, `host`, the user name and password)
//! is bytes, because an escape can give bytes that are not UTF-8 (`%FF`).

/// A URL that did not parse: the URL, and the cause as the source.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid URL {url:?}")]
pub struct ParseError {
    pub url: String,
    #[source]
    pub kind: ParseErrorKind,
}

/// Why a URL did not parse.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ParseErrorKind {
    /// A `%` that is not followed by two hex digits, or an escape that the
    /// part does not allow.
    #[error("invalid escape {0:?}")]
    Escape(String),
    /// A host name has a character that must be escaped.
    #[error("invalid character {0:?} in host name")]
    HostChar(char),
    /// The URL starts with a colon.
    #[error("missing protocol scheme")]
    MissingScheme,
    /// The URL has an ASCII control character.
    #[error("invalid control character")]
    ControlChar,
    /// A relative URL has a colon in its first path segment.
    #[error("first path segment cannot contain a colon")]
    ColonInFirstSegment,
    /// The user information has a character that is not allowed.
    #[error("invalid user information")]
    Userinfo,
    /// The port after the host is not digits.
    #[error("invalid port {0:?} after host")]
    Port(String),
    /// A `[` that is not at the start of the host, or an IPv4 address in
    /// brackets.
    #[error("invalid IP literal")]
    IpLiteral,
    /// A `[` with no `]`.
    #[error("missing ']' in host")]
    MissingBracket,
    /// The address in brackets is not an IPv6 address.
    #[error("invalid host")]
    Host(#[source] AddrError),
}

/// An IP address that did not parse: the text, the reason, and the text at
/// the place of the failure.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid IP address {addr:?}: {reason}{}", at_suffix(.at.as_deref()))]
pub struct AddrError {
    pub addr: String,
    pub reason: &'static str,
    pub at: Option<String>,
}

fn at_suffix(at: Option<&str>) -> String {
    at.map(|a| format!(" (at {a:?})")).unwrap_or_default()
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// The parts of a URL that are escaped by their own rules.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Path,
    Host,
    Zone,
    UserPassword,
    Fragment,
}

/// True when byte `c` must be written as `%XX` in a part of the given
/// kind (RFC 3986 2.2, 2.3 and 3.2.2).
fn should_escape(c: u8, mode: Mode) -> bool {
    if c.is_ascii_alphanumeric() {
        return false;
    }
    if matches!(mode, Mode::Host | Mode::Zone)
        && matches!(
            c,
            b'!' | b'$'
                | b'&'
                | b'\''
                | b'('
                | b')'
                | b'*'
                | b'+'
                | b','
                | b';'
                | b'='
                | b':'
                | b'['
                | b']'
                | b'<'
                | b'>'
                | b'"'
        )
    {
        return false;
    }
    match c {
        b'-' | b'_' | b'.' | b'~' => return false,
        b'$' | b'&' | b'+' | b',' | b'/' | b':' | b';' | b'=' | b'?' | b'@' => match mode {
            Mode::Path => return c == b'?',
            Mode::UserPassword => return matches!(c, b'@' | b'/' | b'?' | b':'),
            Mode::Fragment => return false,
            Mode::Host | Mode::Zone => {}
        },
        _ => {}
    }
    !(mode == Mode::Fragment && matches!(c, b'!' | b'(' | b')' | b'*'))
}

fn unhex(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        _ => c - b'A' + 10,
    }
}

/// The bytes of a part with each `%XX` decoded. An escape that is not
/// two hex digits, an escape that a host does not allow, and a host
/// character that must be escaped are errors.
fn unescape(s: &[u8], mode: Mode) -> Result<Vec<u8>, ParseErrorKind> {
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            b'%' => {
                if i + 2 >= s.len()
                    || !s[i + 1].is_ascii_hexdigit()
                    || !s[i + 2].is_ascii_hexdigit()
                {
                    let bad = &s[i..s.len().min(i + 3)];
                    return Err(ParseErrorKind::Escape(lossy(bad)));
                }
                let bad = || ParseErrorKind::Escape(lossy(&s[i..i + 3]));
                if mode == Mode::Host && unhex(s[i + 1]) < 8 && &s[i..i + 3] != b"%25" {
                    return Err(bad());
                }
                if mode == Mode::Zone {
                    let v = unhex(s[i + 1]) << 4 | unhex(s[i + 2]);
                    if &s[i..i + 3] != b"%25" && v != b' ' && should_escape(v, Mode::Host) {
                        return Err(bad());
                    }
                }
                i += 3;
            }
            c => {
                if matches!(mode, Mode::Host | Mode::Zone) && c < 0x80 && should_escape(c, mode) {
                    return Err(ParseErrorKind::HostChar(char::from(c)));
                }
                i += 1;
            }
        }
    }
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            b'%' => {
                out.push(unhex(s[i + 1]) << 4 | unhex(s[i + 2]));
                i += 3;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    Ok(out)
}

/// A part with each byte that must be escaped written as `%XX`.
fn escape(s: &[u8], mode: Mode) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for &c in s {
        if should_escape(c, mode) {
            out.push('%');
            out.push(HEX[usize::from(c >> 4)] as char);
            out.push(HEX[usize::from(c & 15)] as char);
        } else {
            out.push(c as char);
        }
    }
    out
}

/// The user information of a URL (`user:password@`), decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Userinfo {
    pub username: Vec<u8>,
    /// The password, when the URL has one (even an empty one).
    pub password: Option<Vec<u8>>,
}

/// The escaped user name, and `:` and the escaped password when there is
/// one.
impl std::fmt::Display for Userinfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&escape(&self.username, Mode::UserPassword))?;
        if let Some(p) = &self.password {
            write!(f, ":{}", escape(p, Mode::UserPassword))?;
        }
        Ok(())
    }
}

/// A URL split into its parts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Url {
    /// In lower case; empty for a relative URL.
    pub scheme: String,
    /// The text after `scheme:` when it does not start with `/`
    /// (`mailto:a@b`).
    pub opaque: String,
    pub user: Option<Userinfo>,
    /// The decoded host and port (an IPv6 host in brackets).
    pub host: Vec<u8>,
    /// The decoded path.
    pub path: Vec<u8>,
    /// The path as written, when the escapes of `path` do not give it
    /// back; else empty.
    pub raw_path: String,
    /// `scheme:/path` with no `//`.
    pub omit_host: bool,
    /// A `?` with an empty query.
    pub force_query: bool,
    /// The query as written, with no `?`.
    pub raw_query: String,
    /// The decoded fragment.
    pub fragment: Vec<u8>,
    /// The fragment as written, when the escapes of `fragment` do not give
    /// it back; else empty.
    pub raw_fragment: String,
}

/// Parses an absolute or relative URL. The error names the part of the URL
/// that failed (the URL with no fragment, unless the fragment failed).
pub fn parse(raw: &str) -> Result<Url, ParseError> {
    let (u, frag) = match raw.split_once('#') {
        Some((u, f)) => (u, Some(f)),
        None => (raw, None),
    };
    let wrap = |url: &str, kind| ParseError {
        url: url.to_string(),
        kind,
    };
    let mut url = parse_no_fragment(u).map_err(|e| wrap(u, e))?;
    if let Some(f) = frag.filter(|f| !f.is_empty()) {
        url.set_fragment(f).map_err(|e| wrap(raw, e))?;
    }
    Ok(url)
}

/// The scheme (letters, then letters, digits, `+`, `-` and `.`, before a
/// `:`) and the rest; an empty scheme when there is none.
fn get_scheme(raw: &str) -> Result<(&str, &str), ParseErrorKind> {
    for (i, c) in raw.bytes().enumerate() {
        match c {
            b'a'..=b'z' | b'A'..=b'Z' => {}
            b'0'..=b'9' | b'+' | b'-' | b'.' if i > 0 => {}
            b':' if i == 0 => return Err(ParseErrorKind::MissingScheme),
            b':' => return Ok((&raw[..i], &raw[i + 1..])),
            _ => return Ok(("", raw)),
        }
    }
    Ok(("", raw))
}

/// Parses a URL that has no fragment.
fn parse_no_fragment(raw: &str) -> Result<Url, ParseErrorKind> {
    if raw.bytes().any(|b| b < b' ' || b == 0x7f) {
        return Err(ParseErrorKind::ControlChar);
    }
    let mut url = Url::default();
    if raw == "*" {
        url.path = b"*".to_vec();
        return Ok(url);
    }
    let (scheme, mut rest) = get_scheme(raw)?;
    url.scheme = scheme.to_ascii_lowercase();
    if rest.ends_with('?') && rest.matches('?').count() == 1 {
        url.force_query = true;
        rest = &rest[..rest.len() - 1];
    } else if let Some((r, q)) = rest.split_once('?') {
        url.raw_query = q.to_string();
        rest = r;
    }
    if !rest.starts_with('/') {
        if !url.scheme.is_empty() {
            url.opaque = rest.to_string();
            return Ok(url);
        }
        if rest.split('/').next().is_some_and(|s| s.contains(':')) {
            return Err(ParseErrorKind::ColonInFirstSegment);
        }
    }
    if (!url.scheme.is_empty() || !rest.starts_with("///")) && rest.starts_with("//") {
        let (authority, path) = match rest[2..].find('/') {
            Some(i) => (&rest[2..2 + i], &rest[2 + i..]),
            None => (&rest[2..], ""),
        };
        let (user, host) = parse_authority(authority)?;
        url.user = user;
        url.host = host;
        rest = path;
    } else if !url.scheme.is_empty() && rest.starts_with('/') {
        url.omit_host = true;
    }
    url.set_path(rest)?;
    Ok(url)
}

/// True when the user information has only the characters of RFC 3986
/// 3.2.1 (and `@`).
fn valid_userinfo(s: &str) -> bool {
    s.chars().all(|r| {
        r.is_ascii_alphanumeric()
            || matches!(
                r,
                '-' | '.'
                    | '_'
                    | ':'
                    | '~'
                    | '!'
                    | '$'
                    | '&'
                    | '\''
                    | '('
                    | ')'
                    | '*'
                    | '+'
                    | ','
                    | ';'
                    | '='
                    | '%'
                    | '@'
            )
    })
}

/// The user information and the host of an authority (`user@host:port`).
fn parse_authority(authority: &str) -> Result<(Option<Userinfo>, Vec<u8>), ParseErrorKind> {
    let at = authority.rfind('@');
    let host = parse_host(at.map_or(authority, |i| &authority[i + 1..]))?;
    let Some(i) = at else {
        return Ok((None, host));
    };
    let userinfo = &authority[..i];
    if !valid_userinfo(userinfo) {
        return Err(ParseErrorKind::Userinfo);
    }
    let user = match userinfo.split_once(':') {
        None => Userinfo {
            username: unescape(userinfo.as_bytes(), Mode::UserPassword)?,
            password: None,
        },
        Some((name, password)) => Userinfo {
            username: unescape(name.as_bytes(), Mode::UserPassword)?,
            password: Some(unescape(password.as_bytes(), Mode::UserPassword)?),
        },
    };
    Ok((Some(user), host))
}

/// True for "" or `:` and digits.
fn valid_optional_port(port: &str) -> bool {
    port.is_empty() || (port.starts_with(':') && port[1..].bytes().all(|b| b.is_ascii_digit()))
}

/// The decoded host and port. The port starts at the first colon (after
/// the `]` of an IPv6 literal); an IPv6 literal must be a valid address,
/// with an optional zone after `%25`.
fn parse_host(host: &str) -> Result<Vec<u8>, ParseErrorKind> {
    let invalid_port = |p: &str| ParseErrorKind::Port(p.to_string());
    match host.rfind('[') {
        Some(i) if i > 0 => return Err(ParseErrorKind::IpLiteral),
        Some(_) => {
            let Some(close) = host.rfind(']') else {
                return Err(ParseErrorKind::MissingBracket);
            };
            let colon_port = &host[close + 1..];
            if !valid_optional_port(colon_port) {
                return Err(invalid_port(colon_port));
            }
            let port = unescape(colon_port.as_bytes(), Mode::Host)?;
            let name = &host[1..close];
            let mut unescaped = match name.find("%25") {
                Some(z) => {
                    let mut h = unescape(&name.as_bytes()[..z], Mode::Host)?;
                    h.extend(unescape(&name.as_bytes()[z..], Mode::Zone)?);
                    h
                }
                None => unescape(name.as_bytes(), Mode::Host)?,
            };
            if parse_addr(&unescaped)
                .map_err(ParseErrorKind::Host)?
                .0
                .is_ipv4()
            {
                return Err(ParseErrorKind::IpLiteral);
            }
            unescaped.insert(0, b'[');
            unescaped.push(b']');
            unescaped.extend(port);
            return Ok(unescaped);
        }
        None => {}
    }
    if let Some(i) = host.find(':') {
        let colon_port = &host[i..];
        if !valid_optional_port(colon_port) {
            return Err(invalid_port(colon_port));
        }
    }
    unescape(host.as_bytes(), Mode::Host)
}

/// An IPv4 address (four decimal fields, no leading zeros) or an IPv6
/// address (with an optional embedded IPv4 address and an optional zone
/// after `%`), and its zone.
pub fn parse_addr(s: &[u8]) -> Result<(std::net::IpAddr, Option<String>), AddrError> {
    let is_v4 = check_addr(s)?;
    let (addr, zone) = match s.iter().position(|&c| c == b'%') {
        Some(i) => (&s[..i], Some(lossy(&s[i + 1..]))),
        None => (s, None),
    };
    // The checks passed: the text is an address that `std` can read.
    let fail = || AddrError {
        addr: lossy(s),
        reason: "unable to parse IP",
        at: None,
    };
    let text = std::str::from_utf8(addr).map_err(|_| fail())?;
    let ip = if is_v4 {
        std::net::IpAddr::V4(text.parse().map_err(|_| fail())?)
    } else {
        std::net::IpAddr::V6(text.parse().map_err(|_| fail())?)
    };
    Ok((ip, zone))
}

/// The syntax checks of [`parse_addr`], with the reason of a failure: true
/// for an IPv4 address.
fn check_addr(s: &[u8]) -> Result<bool, AddrError> {
    let fail = |reason: &'static str, at: Option<&[u8]>| AddrError {
        addr: lossy(s),
        reason,
        at: at.filter(|a| !a.is_empty()).map(lossy),
    };
    for &c in s {
        match c {
            b'.' => return parse_ipv4_fields(s, 0, s.len(), &fail).map(|()| true),
            b':' => return parse_ipv6(s, &fail).map(|()| false),
            b'%' => return Err(fail("missing IPv6 address", None)),
            _ => {}
        }
    }
    Err(fail("unable to parse IP", None))
}

type Fail<'a> = dyn Fn(&'static str, Option<&[u8]>) -> AddrError + 'a;

/// Checks the four decimal fields of an IPv4 address in
/// `input[off..end]`.
fn parse_ipv4_fields(input: &[u8], off: usize, end: usize, fail: &Fail) -> Result<(), AddrError> {
    let s = &input[off..end];
    let (mut val, mut pos, mut digits) = (0u32, 0, 0);
    for (i, &c) in s.iter().enumerate() {
        match c {
            b'0'..=b'9' => {
                if digits == 1 && val == 0 {
                    return Err(fail("IPv4 field has octet with leading zero", None));
                }
                val = val * 10 + u32::from(c - b'0');
                digits += 1;
                if val > 255 {
                    return Err(fail("IPv4 field has value >255", None));
                }
            }
            b'.' => {
                if i == 0 || i == s.len() - 1 || s[i - 1] == b'.' {
                    return Err(fail(
                        "IPv4 field must have at least one digit",
                        Some(&s[i..]),
                    ));
                }
                if pos == 3 {
                    return Err(fail("IPv4 address too long", None));
                }
                pos += 1;
                val = 0;
                digits = 0;
            }
            _ => return Err(fail("unexpected character", Some(&s[i..]))),
        }
    }
    if pos < 3 {
        return Err(fail("IPv4 address too short", None));
    }
    Ok(())
}

/// Checks the syntax of an IPv6 address: eight groups of up to four hex
/// digits, one `::` at most, an IPv4 address in place of the last two
/// groups, and a zone after `%`.
fn parse_ipv6(input: &[u8], fail: &Fail) -> Result<(), AddrError> {
    let mut s = input;
    let mut zone_len = None;
    if let Some(i) = s.iter().position(|&c| c == b'%') {
        if i + 1 == s.len() {
            return Err(fail("zone must be a non-empty string", None));
        }
        zone_len = Some(s.len() - i - 1);
        s = &s[..i];
    }
    let mut ellipsis = None;
    if s.starts_with(b"::") {
        ellipsis = Some(0);
        s = &s[2..];
        if s.is_empty() {
            return Ok(());
        }
    }
    let mut i = 0;
    while i < 16 {
        let mut off = 0;
        let mut acc = 0u32;
        while off < s.len() {
            let Some(d) = (s[off] as char).to_digit(16) else {
                break;
            };
            acc = (acc << 4) + d;
            if off > 3 {
                return Err(fail("each group must have 4 or less digits", Some(s)));
            }
            if acc > 0xffff {
                return Err(fail("IPv6 field has value >=2^16", Some(s)));
            }
            off += 1;
        }
        if off == 0 {
            return Err(fail(
                "each colon-separated field must have at least one digit",
                Some(s),
            ));
        }
        if s.get(off) == Some(&b'.') {
            if ellipsis.is_none() && i != 12 {
                return Err(fail(
                    "embedded IPv4 address must replace the final 2 fields of the address",
                    Some(s),
                ));
            }
            if i + 4 > 16 {
                return Err(fail(
                    "too many hex fields to fit an embedded IPv4 at the end of the address",
                    Some(s),
                ));
            }
            let end = input.len() - zone_len.map_or(0, |z| z + 1);
            parse_ipv4_fields(input, end - s.len(), end, fail)?;
            s = &[];
            i += 4;
            break;
        }
        i += 2;
        s = &s[off..];
        if s.is_empty() {
            break;
        }
        if s[0] != b':' {
            return Err(fail("unexpected character, want colon", Some(s)));
        } else if s.len() == 1 {
            return Err(fail("colon must be followed by more characters", Some(s)));
        }
        s = &s[1..];
        if s[0] == b':' {
            if ellipsis.is_some() {
                return Err(fail("multiple :: in address", Some(s)));
            }
            ellipsis = Some(i);
            s = &s[1..];
            if s.is_empty() {
                break;
            }
        }
    }
    if !s.is_empty() {
        return Err(fail("trailing garbage after address", Some(s)));
    }
    match (i < 16, ellipsis) {
        (true, None) => Err(fail("address string too short", None)),
        (false, Some(_)) => Err(fail(
            "the :: must expand to at least one field of zeros",
            None,
        )),
        _ => Ok(()),
    }
}

/// True when `s` is a valid escaped form of a part: each byte is a
/// sub-delimiter, `:`, `@`, `[`, `]`, `%` or a byte the part does not
/// escape.
fn valid_encoded(s: &str, mode: Mode) -> bool {
    s.bytes().all(|c| {
        matches!(
            c,
            b'!' | b'$'
                | b'&'
                | b'\''
                | b'('
                | b')'
                | b'*'
                | b'+'
                | b','
                | b';'
                | b'='
                | b':'
                | b'@'
                | b'['
                | b']'
                | b'%'
        ) || !should_escape(c, mode)
    })
}

impl Url {
    /// Sets the path from its escaped text; `raw_path` keeps the text when
    /// its escapes differ from the default ones.
    pub fn set_path(&mut self, p: &str) -> Result<(), ParseErrorKind> {
        self.path = unescape(p.as_bytes(), Mode::Path)?;
        self.raw_path = if escape(&self.path, Mode::Path) == p {
            String::new()
        } else {
            p.to_string()
        };
        Ok(())
    }

    /// Sets the fragment from its escaped text, as [`Url::set_path`].
    fn set_fragment(&mut self, f: &str) -> Result<(), ParseErrorKind> {
        self.fragment = unescape(f.as_bytes(), Mode::Fragment)?;
        self.raw_fragment = if escape(&self.fragment, Mode::Fragment) == f {
            String::new()
        } else {
            f.to_string()
        };
        Ok(())
    }

    /// The escaped path: `raw_path` when it is a valid escaped form of the
    /// path, else the path with the default escapes.
    pub fn escaped_path(&self) -> String {
        if !self.raw_path.is_empty()
            && valid_encoded(&self.raw_path, Mode::Path)
            && unescape(self.raw_path.as_bytes(), Mode::Path).is_ok_and(|p| p == self.path)
        {
            return self.raw_path.clone();
        }
        if self.path == b"*" {
            return "*".into();
        }
        escape(&self.path, Mode::Path)
    }

    /// The escaped fragment, as [`Url::escaped_path`].
    pub fn escaped_fragment(&self) -> String {
        if !self.raw_fragment.is_empty()
            && valid_encoded(&self.raw_fragment, Mode::Fragment)
            && unescape(self.raw_fragment.as_bytes(), Mode::Fragment)
                .is_ok_and(|f| f == self.fragment)
        {
            return self.raw_fragment.clone();
        }
        escape(&self.fragment, Mode::Fragment)
    }

    /// The URL text: the escaped parts, with `//` when there is an
    /// authority, `%2F` for a path that starts with `//` and has no
    /// authority, and `./` before a relative path whose first segment has a
    /// colon.
    fn text(&self) -> String {
        let mut buf = String::new();
        if !self.scheme.is_empty() {
            buf.push_str(&self.scheme);
            buf.push(':');
        }
        if !self.opaque.is_empty() {
            buf.push_str(&self.opaque);
        } else {
            let no_authority = self.host.is_empty() && self.user.is_none();
            if (!self.scheme.is_empty() || !no_authority) && !(self.omit_host && no_authority) {
                if !self.host.is_empty() || !self.path.is_empty() || self.user.is_some() {
                    buf.push_str("//");
                }
                if let Some(u) = &self.user {
                    buf.push_str(&u.to_string());
                    buf.push('@');
                }
                buf.push_str(&escape(&self.host, Mode::Host));
            }
            let mut path = self.escaped_path();
            if self.omit_host && no_authority && path.starts_with("//") {
                buf.push_str("%2F");
                path.remove(0);
            }
            if !path.is_empty() && !path.starts_with('/') && !self.host.is_empty() {
                buf.push('/');
            }
            if buf.is_empty() && path.split('/').next().is_some_and(|s| s.contains(':')) {
                buf.push_str("./");
            }
            buf.push_str(&path);
        }
        if self.force_query || !self.raw_query.is_empty() {
            buf.push('?');
            buf.push_str(&self.raw_query);
        }
        if !self.fragment.is_empty() {
            buf.push('#');
            buf.push_str(&self.escaped_fragment());
        }
        buf
    }

    /// `r` resolved against `self` (RFC 3986 5.2).
    pub fn resolve_reference(&self, r: &Url) -> Url {
        let mut url = r.clone();
        if r.scheme.is_empty() {
            url.scheme = self.scheme.clone();
        }
        // The paths below are escaped paths, so they unescape.
        if !r.scheme.is_empty() || !r.host.is_empty() || r.user.is_some() {
            let _ = url.set_path(&resolve_path(&r.escaped_path(), ""));
            return url;
        }
        if !r.opaque.is_empty() {
            url.user = None;
            url.host.clear();
            url.path.clear();
            return url;
        }
        if r.path.is_empty() && !r.force_query && r.raw_query.is_empty() {
            url.raw_query = self.raw_query.clone();
            if r.fragment.is_empty() {
                url.fragment = self.fragment.clone();
                url.raw_fragment = self.raw_fragment.clone();
            }
        }
        if r.path.is_empty() && !self.opaque.is_empty() {
            url.opaque = self.opaque.clone();
            url.user = None;
            url.host.clear();
            url.path.clear();
            return url;
        }
        url.host = self.host.clone();
        url.user = self.user.clone();
        let _ = url.set_path(&resolve_path(&self.escaped_path(), &r.escaped_path()));
        url
    }
}

impl std::fmt::Display for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text())
    }
}

/// `r` merged with `base` (RFC 3986 5.2.3), then the dot segments removed
/// (5.2.4).
fn resolve_path(base: &str, r: &str) -> String {
    let full = if r.is_empty() {
        base.to_string()
    } else if !r.starts_with('/') {
        let i = base.rfind('/').map_or(0, |i| i + 1);
        format!("{}{r}", &base[..i])
    } else {
        r.to_string()
    };
    if full.is_empty() {
        return String::new();
    }
    let mut dst = String::with_capacity(full.len() + 1);
    dst.push('/');
    let mut first = true;
    let mut last = "";
    for elem in full.split('/') {
        last = elem;
        match elem {
            "." => first = false,
            ".." => {
                match dst[1..].rfind('/') {
                    Some(i) => dst.truncate(i + 1),
                    None => dst.truncate(1),
                }
                first = dst.len() == 1;
            }
            _ => {
                if !first {
                    dst.push('/');
                }
                dst.push_str(elem);
                first = false;
            }
        }
    }
    if last == "." || last == ".." {
        dst.push('/');
    }
    if dst.len() > 1 && dst.as_bytes()[1] == b'/' {
        dst.remove(0);
    }
    dst
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(base: &str, r: &str) -> String {
        parse(base)
            .unwrap()
            .resolve_reference(&parse(r).unwrap())
            .to_string()
    }

    #[test]
    fn rfc3986_examples() {
        let base = "http://a/b/c/d;p?q";
        for (r, want) in [
            ("g:h", "g:h"),
            ("g", "http://a/b/c/g"),
            ("./g", "http://a/b/c/g"),
            ("g/", "http://a/b/c/g/"),
            ("/g", "http://a/g"),
            ("//g", "http://g"),
            ("?y", "http://a/b/c/d;p?y"),
            ("g?y", "http://a/b/c/g?y"),
            ("#s", "http://a/b/c/d;p?q#s"),
            ("", "http://a/b/c/d;p?q"),
            ("../..", "http://a/"),
            ("../../../g", "http://a/g"),
            ("g;x=1/../y", "http://a/b/c/y"),
        ] {
            assert_eq!(resolve(base, r), want, "{r}");
        }
    }

    #[test]
    fn errors() {
        let kind = |s: &str| parse(s).unwrap_err().kind;
        assert_eq!(kind(":x"), ParseErrorKind::MissingScheme);
        assert_eq!(kind("http://a:b/"), ParseErrorKind::Port(":b".into()));
        assert_eq!(kind("http://[::1/"), ParseErrorKind::MissingBracket);
        assert_eq!(kind("http://[1.2.3.4]/"), ParseErrorKind::IpLiteral);
        assert_eq!(kind("%zz"), ParseErrorKind::Escape("%zz".into()));
        assert!(matches!(
            kind("http://[::1::2]/"),
            ParseErrorKind::Host(AddrError {
                reason: "multiple :: in address",
                ..
            })
        ));
        let e = parse("http://a:b/").unwrap_err();
        assert_eq!(e.to_string(), "invalid URL \"http://a:b/\"");
        assert_eq!(
            std::error::Error::source(&e).map(ToString::to_string),
            Some("invalid port \":b\" after host".to_string())
        );
    }

    /// URLs that no parse gives.
    #[test]
    fn string_of_built_urls() {
        let built = |scheme: &str, omit_host: bool, host: &str, path: &str| {
            let mut u = Url {
                scheme: scheme.into(),
                omit_host,
                host: host.as_bytes().to_vec(),
                ..Url::default()
            };
            u.set_path(path).unwrap();
            u.to_string()
        };
        assert_eq!(built("s", true, "", "//x/y"), "s:%2F/x/y");
        assert_eq!(built("", true, "", "//x"), "%2F/x");
        assert_eq!(built("", false, "h", "a/b"), "//h/a/b");
        assert_eq!(built("", false, "", "a:b/c"), "./a:b/c");
        assert_eq!(built("", false, "", "a/b:c"), "a/b:c");
        assert_eq!(built("s", false, "", "a:b"), "s://a:b");
    }

    #[test]
    fn userinfo_and_escape() {
        let u = parse("https://us%40er:p%3Aw@h.example/a%2Fb?x=1#f%20g").unwrap();
        let user = u.user.as_ref().unwrap();
        assert_eq!(user.username, b"us@er");
        assert_eq!(user.password.as_deref(), Some(&b"p:w"[..]));
        assert_eq!(u.path, b"/a/b");
        assert_eq!(
            u.to_string(),
            "https://us%40er:p%3Aw@h.example/a%2Fb?x=1#f%20g"
        );
    }
}
