//! The proxy of a request, from the environment variables `HTTP_PROXY`,
//! `HTTPS_PROXY` and `NO_PROXY` (each also in lower case).
//!
//! A host name that is not ASCII is compared as it is, not in its IDNA
//! form.

use std::net::IpAddr;

use crate::url::{self, Url};

/// The proxy settings, as text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProxyConfig {
    pub http_proxy: String,
    pub https_proxy: String,
    pub no_proxy: String,
    /// The process is a CGI program (`REQUEST_METHOD` is set): `HTTP_PROXY`
    /// can then come from a request header, so it is refused.
    pub cgi: bool,
}

impl ProxyConfig {
    /// Reads the settings from the environment. For each setting, the upper
    /// case variable is read first; an empty variable is not set.
    pub fn from_environment() -> ProxyConfig {
        let any = |names: [&str; 2]| {
            names
                .iter()
                .filter_map(|n| std::env::var(n).ok())
                .find(|v| !v.is_empty())
                .unwrap_or_default()
        };
        ProxyConfig {
            http_proxy: any(["HTTP_PROXY", "http_proxy"]),
            https_proxy: any(["HTTPS_PROXY", "https_proxy"]),
            no_proxy: any(["NO_PROXY", "no_proxy"]),
            cgi: std::env::var("REQUEST_METHOD").is_ok_and(|v| !v.is_empty()),
        }
    }

    /// Parses the settings one time, and gives the function that selects
    /// the proxy of a request.
    pub fn proxy_func(&self) -> ProxyFunc {
        let mut f = ProxyFunc {
            cgi: self.cgi,
            http_proxy: parse_proxy(&self.http_proxy),
            https_proxy: parse_proxy(&self.https_proxy),
            ip_matchers: Vec::new(),
            domain_matchers: Vec::new(),
            all: false,
        };
        for p in self.no_proxy.split(',') {
            let p = p.trim().to_ascii_lowercase();
            if p.is_empty() {
                continue;
            }
            if p == "*" {
                f.all = true;
                break;
            }
            if let Some((net, bits)) = parse_cidr(&p) {
                f.ip_matchers.push(IpMatcher::Cidr(net, bits));
                continue;
            }
            let (host, port) = match split_host_port(&p) {
                Some((h, port)) => (
                    h.strip_prefix('[')
                        .and_then(|h| h.strip_suffix(']'))
                        .unwrap_or(h)
                        .to_string(),
                    port.to_string(),
                ),
                None => (p.clone(), String::new()),
            };
            if let Some(ip) = parse_ip(&host) {
                f.ip_matchers.push(IpMatcher::Ip(ip, port));
                continue;
            }
            if host.is_empty() {
                continue;
            }
            // "*.example.com" is ".example.com".
            let host = if host.starts_with("*.") {
                &host[1..]
            } else {
                &host[..]
            };
            let (host, match_host) = if host.starts_with('.') {
                (host.to_string(), false)
            } else {
                (format!(".{host}"), true)
            };
            f.domain_matchers.push(DomainMatcher {
                host,
                port,
                match_host,
            });
        }
        f
    }
}

/// Parses a proxy setting: a proxy with no scheme is an HTTP proxy. A value that
/// is not a URL is no proxy.
fn parse_proxy(proxy: &str) -> Option<Url> {
    if proxy.is_empty() {
        return None;
    }
    let parsed = url::parse(proxy);
    if parsed
        .as_ref()
        .map_or(true, |u| u.scheme.is_empty() || u.host.is_empty())
    {
        if let Ok(u) = url::parse(&format!("http://{proxy}")) {
            return Some(u);
        }
    }
    parsed.ok()
}

/// A program that runs as CGI (`REQUEST_METHOD` is set) does not use
/// `HTTP_PROXY`: a request header can set that variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("refusing to use HTTP_PROXY in a CGI environment")]
pub struct CgiProxy;

/// An IPv4 or IPv6 address with no zone.
fn parse_ip(s: &str) -> Option<IpAddr> {
    match url::parse_addr(s.as_bytes()) {
        Ok((ip, None)) => Some(ip),
        _ => None,
    }
}

/// A CIDR block (`addr/bits`): the network and its prefix length.
fn parse_cidr(s: &str) -> Option<(IpAddr, u32)> {
    let (addr, bits) = s.split_once('/')?;
    let ip = parse_ip(addr)?;
    if bits.is_empty() || !bits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let bits: u32 = bits.parse().ok()?;
    let max = if ip.is_ipv4() { 32 } else { 128 };
    (bits <= max).then_some((ip, bits))
}

/// Splits `host:port` or `[host]:port` into the host and the port. `None`
/// if there is no port or the brackets are wrong.
fn split_host_port(hostport: &str) -> Option<(&str, &str)> {
    let i = hostport.rfind(':')?;
    let (host, j, k) = if hostport.starts_with('[') {
        let end = hostport.find(']')?;
        if end + 1 != i {
            return None;
        }
        (&hostport[1..end], 1, end + 1)
    } else {
        let host = &hostport[..i];
        if host.contains(':') {
            return None;
        }
        (host, 0, 0)
    };
    if hostport[j..].contains('[') || hostport[k..].contains(']') {
        return None;
    }
    Some((host, &hostport[i + 1..]))
}

/// The 128 bits of an address; an IPv4 address is mapped into IPv6, so an
/// IPv4 address and its mapped form are equal.
fn bits128(ip: IpAddr) -> u128 {
    match ip {
        IpAddr::V4(v4) => u128::from(v4.to_ipv6_mapped()),
        IpAddr::V6(v6) => u128::from(v6),
    }
}

#[derive(Debug, Clone)]
enum IpMatcher {
    Cidr(IpAddr, u32),
    Ip(IpAddr, String),
}

impl IpMatcher {
    fn matches(&self, port: &str, ip: IpAddr) -> bool {
        match self {
            IpMatcher::Cidr(net, bits) => {
                // An IPv4 network holds only IPv4 addresses (and their
                // mapped form).
                let ip = ip.to_canonical();
                if net.is_ipv4() != ip.is_ipv4() {
                    return false;
                }
                let (prefix, total) = if net.is_ipv4() {
                    (96 + bits, 128)
                } else {
                    (*bits, 128)
                };
                let mask = if prefix == 0 {
                    0
                } else {
                    u128::MAX << (total - prefix)
                };
                bits128(*net) & mask == bits128(ip) & mask
            }
            IpMatcher::Ip(m, p) => bits128(*m) == bits128(ip) && (p.is_empty() || p == port),
        }
    }
}

#[derive(Debug, Clone)]
struct DomainMatcher {
    host: String,
    port: String,
    match_host: bool,
}

impl DomainMatcher {
    fn matches(&self, host: &str, port: &str) -> bool {
        (host.ends_with(&self.host) || (self.match_host && host == &self.host[1..]))
            && (self.port.is_empty() || self.port == port)
    }
}

/// The parsed proxy settings: gives the proxy of a request.
#[derive(Debug, Clone)]
pub struct ProxyFunc {
    cgi: bool,
    http_proxy: Option<Url>,
    https_proxy: Option<Url>,
    ip_matchers: Vec<IpMatcher>,
    domain_matchers: Vec<DomainMatcher>,
    all: bool,
}

impl ProxyFunc {
    /// The proxy of a request, or none. An `http` request with an
    /// `HTTP_PROXY` in a CGI program is an error.
    pub fn proxy_for(&self, request: &Url) -> Result<Option<Url>, CgiProxy> {
        let proxy = match request.scheme.as_str() {
            "https" => self.https_proxy.as_ref(),
            "http" => {
                if self.http_proxy.is_some() && self.cgi {
                    return Err(CgiProxy);
                }
                self.http_proxy.as_ref()
            }
            _ => None,
        };
        let Some(proxy) = proxy else {
            return Ok(None);
        };
        Ok(self.use_proxy(request).then(|| proxy.clone()))
    }

    /// Whether a request goes through the proxy: not for `localhost`, a
    /// loopback address, or a host or address that `NO_PROXY` names.
    fn use_proxy(&self, request: &Url) -> bool {
        let (host, port) = host_port(request);
        if host == "localhost" {
            return false;
        }
        let ip = url::parse_addr(host.as_bytes()).ok().map(|(ip, _)| ip);
        if ip.is_some_and(|ip| ip.to_canonical().is_loopback()) {
            return false;
        }
        if self.all {
            return false;
        }
        let host = host.trim().to_ascii_lowercase();
        if let Some(ip) = ip {
            if self.ip_matchers.iter().any(|m| m.matches(&port, ip)) {
                return false;
            }
        } else if self.domain_matchers.iter().any(|m| m.matches(&host, &port)) {
            return false;
        }
        true
    }
}

/// The host name (no brackets) and the port of a URL, with the default
/// port of the scheme.
fn host_port(u: &Url) -> (String, String) {
    let host = String::from_utf8_lossy(&u.host).into_owned();
    let (name, port) = match host.strip_prefix('[') {
        Some(rest) => match rest.split_once(']') {
            Some((name, port)) => (name.to_string(), port.strip_prefix(':').unwrap_or("")),
            None => (rest.to_string(), ""),
        },
        None => match host.split_once(':') {
            Some((name, port)) => (name.to_string(), port),
            None => (host.clone(), ""),
        },
    };
    let port = if port.is_empty() {
        match u.scheme.as_str() {
            "http" => "80",
            "https" => "443",
            _ => "",
        }
    } else {
        port
    };
    (name, port.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_proxy() {
        let f = ProxyConfig {
            http_proxy: "proxy:3128".into(),
            no_proxy: "example.com,10.0.0.0/8,.internal".into(),
            ..Default::default()
        }
        .proxy_func();
        let p = |u: &str| {
            f.proxy_for(&url::parse(u).unwrap())
                .unwrap()
                .map(|u| u.to_string())
        };
        assert_eq!(p("http://a.example.com/"), None);
        assert_eq!(p("http://10.1.1.1/"), None);
        assert_eq!(p("http://x.internal/"), None);
        assert_eq!(p("http://127.0.0.1/"), None);
        assert_eq!(p("http://other/").as_deref(), Some("http://proxy:3128"));
    }
}
