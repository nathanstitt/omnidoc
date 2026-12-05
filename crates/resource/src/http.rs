//! Resources over HTTP(S). Port of Go `http.go` (`HTTPLoader`), with the
//! parts of the Go HTTP client that decide the result: the redirects (at
//! most 10, the `Location` resolved by Go `net/url`), the proxy from the
//! environment, and the transparent gzip decoding.
//!
//! Differences from Go (`docs/port/PORTING.md`, "HTTP loader"):
//!
//! - On a redirect, the `Authorization` header goes only to the origin
//!   (scheme, host and port) of the first request. Go also sends it to the
//!   same host name on another port and to its subdomains.
//! - A transport error does not repeat the URL: Go writes `Get "<url>": `
//!   before it, with the query that the error text otherwise hides.
//! - The trusted roots of TLS are the Mozilla roots (`webpki-roots`), not
//!   the roots of the operating system.

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use omnidoc_gostd::quote;
use omnidoc_gostd::url::{self, Url};

use crate::dataurl::decode_data_url;
use crate::proxy::{ProxyConfig, ProxyFunc};
use crate::{LoadError, Resource, ResourceLoader};

/// The largest body of a response (32 MiB), when the loader gives none.
pub const DEFAULT_MAX_BYTES: i64 = 32 << 20;

/// The time limit of one fetch, with its redirects and its body.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// The most redirects of one fetch (Go: "stopped after 10 redirects").
const MAX_REDIRECTS: usize = 10;

/// Loads references over HTTP(S), relative to the URL of the document, and
/// decodes `data:` URLs. A fetch that fails or is refused is
/// [`LoadError::NotFound`] when the resource is not there (a status that
/// is not 2xx, a body that is too large, a scheme that is not supported),
/// so that a remote resource that is not there is the same as a local one.
#[derive(Debug, Clone)]
pub struct HttpLoader {
    /// The URL of the document. A user name and password in it go in an
    /// `Authorization: Basic` header of each fetch of the same origin.
    pub base: Url,
    /// The largest body of a response; 0 or less is [`DEFAULT_MAX_BYTES`].
    /// A larger body is [`LoadError::NotFound`].
    pub max_bytes: i64,
}

impl HttpLoader {
    pub fn new(base: Url) -> HttpLoader {
        HttpLoader { base, max_bytes: 0 }
    }
}

impl ResourceLoader for HttpLoader {
    fn load(&self, reference: &str) -> Result<Resource, LoadError> {
        let parsed = url::parse(reference).map_err(|_| LoadError::NotFound(quote(reference)))?;
        let u = self.base.resolve_reference(&parsed);
        match u.scheme.as_str() {
            "data" => decode_data_url(&u.opaque),
            "http" | "https" => fetch(&u, self.max_bytes),
            scheme => Err(LoadError::NotFound(format!(
                "{}: unsupported scheme {}",
                quote(reference),
                quote(scheme)
            ))),
        }
    }
}

/// Go `redact`: the URL with no user information and no fragment, and the
/// query written as `?…`: the query can hold a secret (`?token=`).
pub fn redact(u: &Url) -> String {
    let mut r = u.clone();
    r.user = None;
    r.fragment.clear();
    r.raw_fragment.clear();
    if !r.raw_query.is_empty() || r.force_query {
        r.raw_query.clear();
        r.force_query = false;
        return r.string() + "?…";
    }
    r.string()
}

/// Go `HTTPLoader.fetch`.
fn fetch(u: &Url, max_bytes: i64) -> Result<Resource, LoadError> {
    let shown = redact(u);
    let mut outbound = u.clone();
    let auth = outbound.user.take().map(|user| {
        let mut pair = user.username;
        pair.push(b':');
        pair.extend(user.password.unwrap_or_default());
        format!("Basic {}", base64(&pair))
    });
    let response = get(&outbound, auth.as_deref())
        .map_err(|e| LoadError::Other(format!("fetch {shown}: {e}")))?;
    let status = response.status();
    if !(200..=299).contains(&status) {
        return Err(LoadError::NotFound(format!(
            "fetch {shown}: status {status}"
        )));
    }
    let max = if max_bytes <= 0 {
        DEFAULT_MAX_BYTES
    } else {
        max_bytes
    }
    .min(i64::MAX - 1);
    let content_type = response
        .header("content-type")
        .unwrap_or_default()
        .to_string();
    let mut data = Vec::new();
    response
        .into_reader()
        .take(max as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| LoadError::Other(format!("read {shown}: {}", io_text(&e))))?;
    if data.len() as u64 > max as u64 {
        return Err(LoadError::NotFound(format!(
            "{shown}: response exceeds {max} bytes"
        )));
    }
    Ok(Resource { data, content_type })
}

/// The text of a read error: a cut body has the Go text.
fn io_text(e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::UnexpectedEof {
        "unexpected EOF".into()
    } else {
        e.to_string()
    }
}

/// Go `http.Client.Do` of a GET: the response, after the redirects.
fn get(first: &Url, auth: Option<&str>) -> Result<ureq::Response, String> {
    let mut target = first.clone();
    let mut referer: Option<String> = None;
    let mut requests = 0;
    loop {
        if !matches!(target.scheme.as_str(), "http" | "https") {
            return Err(format!(
                "unsupported protocol scheme {}",
                quote(&target.scheme)
            ));
        }
        if target.host.is_empty() {
            return Err("http: no Host in request URL".into());
        }
        let mut request = agent(&target)?.get(&request_url(&target));
        if let Some(auth) = auth.filter(|_| same_origin(first, &target)) {
            request = request.set("Authorization", auth);
        }
        if let Some(r) = &referer {
            request = request.set("Referer", r);
        }
        let response = match request.call() {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => return Err(transport_text(&t)),
        };
        requests += 1;
        let redirect = matches!(response.status(), 301 | 302 | 303 | 307 | 308);
        let location = response.header("location").unwrap_or_default();
        if !redirect || location.is_empty() {
            return Ok(response);
        }
        let next = url::parse(location)
            .map(|loc| target.resolve_reference(&loc))
            .map_err(|e| format!("failed to parse Location header {}: {e}", quote(location)))?;
        if requests >= MAX_REDIRECTS {
            return Err(format!("stopped after {MAX_REDIRECTS} redirects"));
        }
        // Go `refererForURL`, with no fragment (RFC 9110 10.1.3).
        referer = (!(target.scheme == "https" && next.scheme == "http")).then(|| {
            let mut r = target.clone();
            r.fragment.clear();
            r.raw_fragment.clear();
            r.string()
        });
        target = next;
    }
}

/// The URL of a request: Go sends no fragment.
fn request_url(u: &Url) -> String {
    let mut r = u.clone();
    r.user = None;
    r.fragment.clear();
    r.raw_fragment.clear();
    r.string()
}

/// The scheme, the host and the port (with the default port) of two URLs
/// are the same.
fn same_origin(a: &Url, b: &Url) -> bool {
    let port = |u: &Url| {
        let host = String::from_utf8_lossy(&u.host).to_ascii_lowercase();
        let default = if u.scheme == "https" { ":443" } else { ":80" };
        match host.rfind(':').filter(|&i| !host[i..].contains(']')) {
            Some(i) if i + 1 == host.len() => format!("{}{default}", &host[..i]),
            Some(_) => host,
            None => format!("{host}{default}"),
        }
    };
    a.scheme == b.scheme && port(a) == port(b)
}

/// The text of a transport error, with no URL.
fn transport_text(t: &ureq::Transport) -> String {
    let mut text = t.kind().to_string();
    if let Some(m) = t.message() {
        text.push_str(": ");
        text.push_str(m);
    }
    if let Some(source) = std::error::Error::source(t) {
        text.push_str(": ");
        text.push_str(&source.to_string());
    }
    text
}

/// The proxy settings of the environment, read one time (as Go
/// `http.ProxyFromEnvironment`).
fn proxies() -> &'static ProxyFunc {
    static PROXIES: OnceLock<ProxyFunc> = OnceLock::new();
    PROXIES.get_or_init(|| ProxyConfig::from_environment().proxy_func())
}

/// The agent of a request: one for each proxy, which keeps its
/// connections.
fn agent(target: &Url) -> Result<ureq::Agent, String> {
    static AGENTS: OnceLock<Mutex<HashMap<String, ureq::Agent>>> = OnceLock::new();
    let proxy = proxies()
        .proxy_for(target)?
        .map(|p| p.string())
        .unwrap_or_default();
    let mut agents = AGENTS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(agent) = agents.get(&proxy) {
        return Ok(agent.clone());
    }
    let mut builder = ureq::AgentBuilder::new()
        .timeout(REQUEST_TIMEOUT)
        .redirects(0)
        .try_proxy_from_env(false);
    if !proxy.is_empty() {
        let p = ureq::Proxy::new(&proxy).map_err(|e| format!("proxyconnect: {e}"))?;
        builder = builder.proxy(p);
    }
    let agent = builder.build();
    agents.insert(proxy, agent.clone());
    Ok(agent)
}

/// Standard base64 with padding.
fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_like_go() {
        assert_eq!(base64(b"user:pw"), "dXNlcjpwdw==");
        assert_eq!(base64(b"user:"), "dXNlcjo=");
        assert_eq!(base64(b"abc"), "YWJj");
        assert_eq!(base64(b""), "");
    }

    #[test]
    fn origin() {
        let u = |s: &str| url::parse(s).unwrap();
        assert!(same_origin(&u("http://h/a"), &u("http://H:80/b")));
        assert!(!same_origin(&u("http://h/"), &u("http://h:81/")));
        assert!(!same_origin(&u("http://h/"), &u("https://h/")));
        assert!(!same_origin(&u("http://h/"), &u("http://sub.h/")));
        assert!(same_origin(&u("http://[::1]/"), &u("http://[::1]:80/")));
    }

    #[test]
    fn redacted() {
        let u = url::parse("https://u:p@h/a?token=s#f").unwrap();
        assert_eq!(redact(&u), "https://h/a?…");
        assert_eq!(redact(&url::parse("http://h/a#f").unwrap()), "http://h/a");
    }
}
