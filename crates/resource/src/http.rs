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
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::url::{self, Url};

use crate::dataurl::decode_data_url;
use crate::proxy::{CgiProxy, ProxyConfig, ProxyFunc};
use crate::{LoadError, Resource, ResourceLoader};

/// The largest body of a response (32 MiB), when the loader gives none.
pub const DEFAULT_MAX_BYTES: u64 = 32 << 20;

/// The time limit of one fetch, with its redirects and its body.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// The most redirects of one fetch (Go: "stopped after 10 redirects").
const MAX_REDIRECTS: usize = 10;

/// Loads references over HTTP(S), relative to the URL of the document, and
/// decodes `data:` URLs. A fetch that fails or is refused is
/// [`LoadError::NotFound`] when the resource is not there (a status that
/// is not 2xx, a body that is too large, a scheme that is not supported),
/// so that a remote resource that is not there is the same as a local one.
///
/// The loader owns its proxy settings and its connections; a clone shares
/// them.
#[derive(Debug, Clone)]
pub struct HttpLoader {
    /// The URL of the document. A user name and password in it go in an
    /// `Authorization: Basic` header of each fetch of the same origin.
    pub base: Url,
    /// The largest body of a response; [`DEFAULT_MAX_BYTES`] if `None`. A
    /// larger body is [`LoadError::TooLarge`].
    pub max_bytes: Option<u64>,
    client: Arc<Client>,
}

impl HttpLoader {
    /// A loader with the proxy settings of the environment, read now.
    pub fn new(base: Url) -> HttpLoader {
        HttpLoader::with_proxy(base, &ProxyConfig::from_environment())
    }

    /// A loader with these proxy settings.
    pub fn with_proxy(base: Url, proxy: &ProxyConfig) -> HttpLoader {
        HttpLoader {
            base,
            max_bytes: None,
            client: Arc::new(Client {
                proxies: proxy.proxy_func(),
                agents: Mutex::new(HashMap::new()),
            }),
        }
    }
}

/// The proxy settings of a loader, and its agents: one for each proxy,
/// which keeps its connections.
#[derive(Debug)]
struct Client {
    proxies: ProxyFunc,
    agents: Mutex<HashMap<String, ureq::Agent>>,
}

impl ResourceLoader for HttpLoader {
    fn load(&self, reference: &str) -> Result<Resource, LoadError> {
        let parsed =
            url::parse(reference).map_err(|_| LoadError::NotFound(reference.to_string()))?;
        let u = self.base.resolve_reference(&parsed);
        match u.scheme.as_str() {
            "data" => decode_data_url(&u.opaque),
            "http" | "https" => fetch(&self.client, &u, self.max_bytes),
            scheme => Err(LoadError::Scheme {
                reference: reference.to_string(),
                scheme: scheme.to_string(),
            }),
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
        return r.to_string() + "?…";
    }
    r.to_string()
}

/// Go `HTTPLoader.fetch`.
fn fetch(client: &Client, u: &Url, max_bytes: Option<u64>) -> Result<Resource, LoadError> {
    let shown = redact(u);
    let mut outbound = u.clone();
    let auth = outbound.user.take().map(|user| {
        let mut pair = user.username;
        pair.push(b':');
        pair.extend(user.password.unwrap_or_default());
        format!("Basic {}", base64(&pair))
    });
    let response = get(client, &outbound, auth.as_deref()).map_err(|source| LoadError::Fetch {
        url: shown.clone(),
        source,
    })?;
    let status = response.status();
    if !(200..=299).contains(&status) {
        return Err(LoadError::Status { url: shown, status });
    }
    let max = max_bytes.unwrap_or(DEFAULT_MAX_BYTES).min(u64::MAX - 1);
    let content_type = response
        .header("content-type")
        .unwrap_or_default()
        .to_string();
    let mut data = Vec::new();
    response
        .into_reader()
        .take(max + 1)
        .read_to_end(&mut data)
        .map_err(|source| LoadError::Body {
            url: shown.clone(),
            source,
        })?;
    if data.len() as u64 > max {
        return Err(LoadError::TooLarge {
            url: shown,
            limit: max,
        });
    }
    Ok(Resource { data, content_type })
}

/// Why a fetch failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FetchError {
    /// A redirect to a URL that is not HTTP(S).
    #[error("unsupported protocol scheme {0:?}")]
    Scheme(String),
    #[error("no host in request URL")]
    NoHost,
    /// The request failed: no connection, TLS, a timeout.
    #[error(transparent)]
    Transport(Transport),
    /// A redirect with a `Location` that is not a URL.
    #[error("invalid Location header {location:?}")]
    Location {
        location: String,
        #[source]
        source: Box<url::ParseError>,
    },
    #[error("stopped after {0} redirects")]
    Redirects(usize),
    #[error(transparent)]
    CgiProxy(#[from] CgiProxy),
    /// A proxy URL that the HTTP client does not accept.
    #[error("invalid proxy {proxy}")]
    Proxy {
        proxy: String,
        #[source]
        source: Box<ureq::Error>,
    },
}

/// A transport error of the HTTP client. Its text is the kind and the
/// message of the client, without the URL (the URL can hold a secret in
/// its query); the cause is its source.
#[derive(Debug)]
pub struct Transport(Box<ureq::Transport>);

impl std::fmt::Display for Transport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0.kind())?;
        if let Some(m) = self.0.message() {
            write!(f, ": {m}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Transport {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        std::error::Error::source(&*self.0)
    }
}

/// Go `http.Client.Do` of a GET: the response, after the redirects.
fn get(client: &Client, first: &Url, auth: Option<&str>) -> Result<ureq::Response, FetchError> {
    let mut target = first.clone();
    let mut referer: Option<String> = None;
    let mut requests = 0;
    loop {
        if !matches!(target.scheme.as_str(), "http" | "https") {
            return Err(FetchError::Scheme(target.scheme.clone()));
        }
        if target.host.is_empty() {
            return Err(FetchError::NoHost);
        }
        let mut request = agent(client, &target)?.get(&request_url(&target));
        if let Some(auth) = auth.filter(|_| same_origin(first, &target)) {
            request = request.set("Authorization", auth);
        }
        if let Some(r) = &referer {
            request = request.set("Referer", r);
        }
        let response = match request.call() {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => {
                return Err(FetchError::Transport(Transport(Box::new(t))))
            }
        };
        requests += 1;
        let redirect = matches!(response.status(), 301 | 302 | 303 | 307 | 308);
        let location = response.header("location").unwrap_or_default();
        if !redirect || location.is_empty() {
            return Ok(response);
        }
        let next = url::parse(location)
            .map(|loc| target.resolve_reference(&loc))
            .map_err(|e| FetchError::Location {
                location: location.to_string(),
                source: Box::new(e),
            })?;
        if requests >= MAX_REDIRECTS {
            return Err(FetchError::Redirects(MAX_REDIRECTS));
        }
        // Go `refererForURL`, with no fragment (RFC 9110 10.1.3).
        referer = (!(target.scheme == "https" && next.scheme == "http")).then(|| {
            let mut r = target.clone();
            r.fragment.clear();
            r.raw_fragment.clear();
            r.to_string()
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
    r.to_string()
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

/// The agent of a request: one for each proxy of the client.
fn agent(client: &Client, target: &Url) -> Result<ureq::Agent, FetchError> {
    let proxy = client
        .proxies
        .proxy_for(target)?
        .map(|p| p.to_string())
        .unwrap_or_default();
    let mut agents = client.agents.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(agent) = agents.get(&proxy) {
        return Ok(agent.clone());
    }
    let mut builder = ureq::AgentBuilder::new()
        .timeout(REQUEST_TIMEOUT)
        .redirects(0)
        .try_proxy_from_env(false);
    if !proxy.is_empty() {
        let p = ureq::Proxy::new(&proxy).map_err(|e| FetchError::Proxy {
            proxy: proxy.clone(),
            source: Box::new(e),
        })?;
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
