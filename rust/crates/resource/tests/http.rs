//! Differential test of the HTTP loader and of the Go URL port against Go.
//! Go `pkg/resource/porthttp_test.go` (`TestRecordHTTP`) records:
//!
//! - `url.Parse`, `ResolveReference`, `String` and the parts of each URL on
//!   pairs of a base and a reference (`omnidoc_gostd::url`);
//! - the proxy that `httpproxy` selects for a request, from `HTTP_PROXY`,
//!   `HTTPS_PROXY`, `NO_PROXY` and CGI (`omnidoc_resource::proxy`);
//! - `HTTPLoader.Load` against two test servers (`HttpLoader`). This test
//!   serves the same routes (`respond`) on its own two servers.
//!
//! ```text
//! OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/resource -run TestRecordHTTP
//! OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-resource --test http -- --nocapture
//! ```
//!
//! Rules (Go defects not copied, and texts that cannot be the same):
//!
//! - `transport-url-dropped`: Go writes `Get "<url>": ` before an error of
//!   its HTTP client, with the query that the loader hides (`?…`). Rust
//!   does not; the part is removed from the Go text before the compare.
//! - `transport-text`: an error of the connection (refused, TLS) has the
//!   text of the Rust client. The text up to it (`fetch <url>: `) and the
//!   class of the error must be the same.
//! - `redirect-auth-same-origin`: on a redirect, Go sends the
//!   `Authorization` header to the same host name on another port; Rust
//!   sends it only to the same scheme, host and port.
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;

use omnidoc_gostd::quote_bytes;
use omnidoc_gostd::url::{self, Url};
use omnidoc_resource::proxy::ProxyConfig;
use omnidoc_resource::{redact, HttpLoader, ResourceLoader};

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn i64(&mut self) -> i64 {
        i64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    fn bool(&mut self) -> bool {
        self.take(1)[0] == 1
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        self.take(n)
    }
    fn text(&mut self) -> String {
        String::from_utf8(self.bytes().to_vec()).unwrap()
    }
}

fn q(s: &str) -> String {
    quote_bytes(s.as_bytes())
}

/// Go `portURLTranscript`.
fn transcript(base: &str, reference: &str) -> String {
    let mut b = String::new();
    let parts = |b: &mut String, name: &str, u: &Url| {
        let _ = writeln!(b, "{name} {}", u.string());
        let _ = writeln!(
            b,
            "  scheme={} opaque={} host={} path={} rawpath={} query={} force={} frag={} rawfrag={} omit={} escaped={}",
            q(&u.scheme),
            q(&u.opaque),
            quote_bytes(&u.host),
            quote_bytes(&u.path),
            q(&u.raw_path),
            q(&u.raw_query),
            u.force_query,
            quote_bytes(&u.fragment),
            q(&u.raw_fragment),
            u.omit_host,
            q(&u.escaped_path()),
        );
        if let Some(user) = &u.user {
            let _ = writeln!(
                b,
                "  user={} password={} set={}",
                quote_bytes(&user.username),
                quote_bytes(user.password.as_deref().unwrap_or_default()),
                user.password.is_some()
            );
        }
    };
    let bu = url::parse(base);
    match &bu {
        Ok(u) => parts(&mut b, "base", u),
        Err(e) => {
            let _ = writeln!(b, "base error {e}");
        }
    }
    let ru = url::parse(reference);
    match &ru {
        Ok(u) => parts(&mut b, "ref", u),
        Err(e) => {
            let _ = writeln!(b, "ref error {e}");
        }
    }
    if let (Ok(bu), Ok(ru)) = (&bu, &ru) {
        let res = bu.resolve_reference(ru);
        parts(&mut b, "resolved", &res);
        let _ = writeln!(b, "redact {}", redact(&res));
    }
    b
}

/// The addresses of the two servers.
struct Servers {
    srv: String,
    srv2: String,
    local: String,
}

/// Writes a response.
fn reply(out: &mut Vec<u8>, code: u16, headers: &[(&str, String)], body: &[u8]) {
    let _ = write!(out, "HTTP/1.1 {code} X\r\n");
    for (n, v) in headers {
        let _ = write!(out, "{n}: {v}\r\n");
    }
    out.extend_from_slice(b"Connection: close\r\n\r\n");
    out.extend_from_slice(body);
}

/// A response with a body (Go `text`): no `Content-Type` when `ct` is empty.
fn text(out: &mut Vec<u8>, code: u16, ct: &str, body: &[u8]) {
    let mut h = vec![("Content-Length", body.len().to_string())];
    if !ct.is_empty() {
        h.push(("Content-Type", ct.to_string()));
    }
    reply(out, code, &h, body);
}

fn redirect(out: &mut Vec<u8>, code: u16, loc: &str) {
    reply(
        out,
        code,
        &[
            ("Location", loc.to_string()),
            ("Content-Type", "text/plain".into()),
            ("Content-Length", "5".into()),
        ],
        b"moved",
    );
}

/// Go `portHTTPHandler`: the response to a request.
fn respond(stream: &mut TcpStream, servers: &Servers, gzip: &[u8]) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let target = line.split(' ').nth(1).unwrap_or("/").to_string();
    let mut authorization = None;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
            break;
        }
        if let Some((name, value)) = h.split_once(':') {
            if name.eq_ignore_ascii_case("authorization") {
                authorization = Some(value.trim().to_string());
            }
        }
    }
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let mut out: Vec<u8> = Vec::new();
    let o = &mut out;
    match path {
        "/page.html" => text(o, 200, "text/html; charset=utf-8", b"<p>page</p>"),
        "/dir/style.css" => text(o, 200, "text/css", b"p{color:red}"),
        "/dir/img.png" => text(o, 200, "image/png", b"\x89PNG\r\n\x1a\nfake"),
        "/noct" => text(o, 200, "", b"raw"),
        "/empty-200" => text(o, 200, "text/plain", b""),
        p if p.starts_with("/status/") => {
            let code: u16 = p["/status/".len()..].parse().unwrap();
            if code == 204 || code == 304 {
                reply(o, code, &[], b"");
            } else {
                text(o, code, "text/plain", b"status");
            }
        }
        p if p.starts_with("/r/") => {
            let n: u32 = p["/r/".len()..].parse().unwrap();
            if n == 0 {
                text(o, 200, "text/plain", b"end");
            } else {
                let mut loc = format!("/r/{}", n - 1);
                if !query.is_empty() {
                    loc = format!("{loc}?{query}");
                }
                redirect(o, 302, &loc);
            }
        }
        "/r301" | "/r303" | "/r307" | "/r308" => {
            redirect(o, path[2..].parse().unwrap(), "/page.html");
        }
        "/rel-redirect" => redirect(o, 302, "dir/style.css"),
        "/redirect-srv2" => redirect(o, 302, &format!("http://{}/echo-auth", servers.srv2)),
        "/redirect-local" => {
            redirect(o, 302, &format!("http://{}/echo-auth", servers.local));
        }
        "/redirect-nowhere" => text(o, 302, "text/plain", b"no location"),
        "/redirect-bad" => redirect(o, 302, "http://[::1/x"),
        "/redirect-mailto" => redirect(o, 302, "mailto:x@y"),
        "/echo-auth" => {
            let a = authorization.clone().unwrap_or_else(|| "none".into());
            text(o, 200, "text/plain", a.as_bytes());
        }
        "/auth" => {
            if authorization.as_deref() == Some("Basic dXNlcjpwdw==") {
                text(o, 200, "text/plain", b"secret");
            } else {
                text(o, 401, "text/plain", b"no");
            }
        }
        "/big" => {
            let n: usize = query
                .split('&')
                .find_map(|kv| kv.strip_prefix("n="))
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            text(o, 200, "text/plain", "x".repeat(n).as_bytes());
        }
        "/gzip" => reply(
            o,
            200,
            &[
                ("Content-Encoding", "gzip".into()),
                ("Content-Type", "text/plain".into()),
                ("Content-Length", gzip.len().to_string()),
            ],
            gzip,
        ),
        p if p.starts_with("/echo-path/") => text(o, 200, "text/plain", target.as_bytes()),
        "/chunked" => reply(
            o,
            200,
            &[
                ("Content-Type", "text/plain".into()),
                ("Transfer-Encoding", "chunked".into()),
            ],
            b"4\r\nchun\r\n3\r\nked\r\n0\r\n\r\n",
        ),
        "/lying-length" => reply(
            o,
            200,
            &[
                ("Content-Type", "text/plain".into()),
                ("Content-Length", "100".into()),
            ],
            b"short",
        ),
        _ => text(o, 404, "text/plain", b"not here"),
    }
    let _ = stream.write_all(&out);
    let _ = stream.flush();
}

/// Starts a server on 127.0.0.1 that answers each request in a thread.
fn serve(listener: TcpListener, servers: Arc<Servers>, gzip: Arc<Vec<u8>>) {
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let (servers, gzip) = (servers.clone(), gzip.clone());
            std::thread::spawn(move || respond(&mut stream, &servers, &gzip));
        }
    });
}

/// Go writes `Get "<url>": ` before an error of its client.
fn drop_transport_url(text: &str) -> Option<String> {
    let start = text.find(": Get \"")? + 2;
    let end = start + text[start..].find("\": ")? + 3;
    Some(format!("{}{}", &text[..start], &text[end..]))
}

#[test]
fn http_matches_go() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("http: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let data =
        std::fs::read(std::path::Path::new(&dir).join("http-cases.bin")).expect("http-cases.bin");
    assert_eq!(&data[..8], b"ODHTTP1\0");
    let mut r = Reader(&data[8..]);

    let mut url_differences = 0;
    let n = r.u32();
    for _ in 0..n {
        let (base, reference, want) = (r.text(), r.text(), r.text());
        let got = transcript(&base, &reference);
        if got != want {
            url_differences += 1;
            if url_differences <= 10 {
                eprintln!("url {base:?} + {reference:?}:\n--- go\n{want}--- rust\n{got}");
            }
        }
    }
    eprintln!("http: {n} URL pairs, {url_differences} differ");

    let mut proxy_differences = 0;
    let n = r.u32();
    for _ in 0..n {
        let env: Vec<String> = (0..4).map(|_| r.text()).collect();
        let (raw, want) = (r.text(), r.text());
        let f = ProxyConfig {
            http_proxy: env[0].clone(),
            https_proxy: env[1].clone(),
            no_proxy: env[2].clone(),
            cgi: !env[3].is_empty(),
        }
        .proxy_func();
        let got = match f.proxy_for(&url::parse(&raw).unwrap()) {
            Err(e) => format!("error {e}"),
            Ok(None) => "none".into(),
            Ok(Some(p)) => p.string(),
        };
        if got != want {
            proxy_differences += 1;
            eprintln!("proxy {env:?} {raw}: go {want:?}, rust {got:?}");
        }
    }
    eprintln!("http: {n} proxy cases, {proxy_differences} differ");

    let gzip = Arc::new(r.bytes().to_vec());
    let (l1, l2) = (
        TcpListener::bind("127.0.0.1:0").unwrap(),
        TcpListener::bind("127.0.0.1:0").unwrap(),
    );
    let (p1, p2) = (
        l1.local_addr().unwrap().port(),
        l2.local_addr().unwrap().port(),
    );
    let servers = Arc::new(Servers {
        srv: format!("127.0.0.1:{p1}"),
        srv2: format!("127.0.0.1:{p2}"),
        local: format!("localhost:{p1}"),
    });
    serve(l1, servers.clone(), gzip.clone());
    serve(l2, servers.clone(), gzip.clone());
    let expand = |s: &str| {
        s.replace("$SRV2", &servers.srv2)
            .replace("$SRV", &servers.srv)
            .replace("$LOCAL", &servers.local)
    };
    let mask = |s: &str| {
        s.replace(&servers.srv2, "$SRV2")
            .replace(&servers.srv, "$SRV")
            .replace(&servers.local, "$LOCAL")
    };
    let (mut loads, mut load_differences) = (0, 0);
    let (mut url_dropped, mut transport, mut auth_origin) = (0, 0, 0);
    let n = r.u32();
    for _ in 0..n {
        let (base, reference, max) = (r.text(), r.text(), r.i64());
        let want = if r.bool() {
            Ok((r.bytes().to_vec(), r.text()))
        } else {
            Err((r.bool(), r.text()))
        };
        loads += 1;
        let loader = HttpLoader {
            base: url::parse(&expand(&base)).unwrap(),
            max_bytes: max,
        };
        let got = match loader.load(&expand(&reference)) {
            Ok(res) => Ok((res.data, res.content_type)),
            Err(e) => Err((e.is_not_found(), mask(&e.to_string()))),
        };
        let same = match (&want, &got) {
            (Ok(w), Ok(g)) if w == g => true,
            (Ok((w, _)), Ok((g, _)))
                if reference == "redirect-srv2"
                    && base.contains('@')
                    && w.starts_with(b"Basic ")
                    && g == b"none" =>
            {
                auth_origin += 1;
                true
            }
            (Err(w), Err(g)) if w == g => true,
            (Err((false, w)), Err((false, g))) => match drop_transport_url(w) {
                Some(w) if &w == g => {
                    url_dropped += 1;
                    true
                }
                Some(w) => {
                    // The prefix "fetch <url>: " and the class.
                    let prefix = |t: &str| t.find(": ").map(|i| t[..i + 2].to_string());
                    let fetch = w.starts_with("fetch ") && prefix(&w) == prefix(g);
                    if fetch {
                        transport += 1;
                    }
                    fetch
                }
                None => false,
            },
            _ => false,
        };
        if !same {
            load_differences += 1;
            eprintln!("load {base} + {reference:?} (max {max}):\n  go   {want:?}\n  rust {got:?}");
        }
    }
    eprintln!(
        "http: {loads} loads, {load_differences} differ; rules: transport-url-dropped {url_dropped}, transport-text {transport}, redirect-auth-same-origin {auth_origin}"
    );
    assert_eq!(
        url_differences + proxy_differences + load_differences,
        0,
        "the HTTP loader differs from Go"
    );
}
