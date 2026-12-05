//! `Document::open_url` (Go `OpenURL`): the error texts of Go, and a page
//! whose image is fetched relative to its URL from a local server.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

use omnidoc::{Document, ErrorKind, OpenOptions};

/// A server that gives `/page.html` (with an image `img/dot.png`) and
/// `/img/dot.png`, and 404 for any other path.
fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let mut png = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png, 2, 2);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&[255, 0, 0, 255].repeat(4)).unwrap();
    }
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut line = String::new();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let _ = reader.read_line(&mut line);
            loop {
                let mut h = String::new();
                if reader.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                    break;
                }
            }
            let path = line.split(' ').nth(1).unwrap_or("/").to_string();
            let (code, ct, body): (u16, &str, Vec<u8>) = match path.as_str() {
                "/page.html" => (
                    200,
                    "text/html",
                    b"<p>text</p><img src=\"img/dot.png\" width=\"20\" height=\"20\">".to_vec(),
                ),
                "/img/dot.png" => (200, "image/png", png.clone()),
                _ => (404, "text/plain", b"no".to_vec()),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {code} X\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(&body);
        }
    });
    addr
}

#[test]
fn errors_like_go() {
    let err = |u: &str| Document::open_url(u, OpenOptions::new()).err().unwrap();
    assert_eq!(err("").to_string(), "omnidoc: open url: empty URL");
    let e = err("ftp://h/x");
    assert_eq!(e.kind(), ErrorKind::UnsupportedScheme);
    assert_eq!(
        e.to_string(),
        "omnidoc: open url \"ftp://h/x\": unsupported URL scheme (\"ftp\")"
    );
    assert_eq!(
        err("http://[::1/x").to_string(),
        "omnidoc: open url \"http://[::1/x\": parse \"http://[::1/x\": missing ']' in host"
    );
}

#[test]
fn page_and_image_from_server() {
    let addr = serve();
    let logs = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let sink = logs.clone();
    let opts = OpenOptions::new().logf(std::sync::Arc::new(move |m: &str| {
        sink.lock().unwrap().push_str(m);
    }));
    let doc = Document::open(&format!("http://{addr}/page.html"), opts).unwrap();
    assert_eq!(doc.page_count(), 1);
    let log = logs.lock().unwrap().clone();
    assert!(!log.contains("image"), "{log}");

    let e = Document::open(&format!("http://{addr}/none.html"), OpenOptions::new())
        .err()
        .unwrap();
    assert_eq!(e.kind(), ErrorKind::NotFound);
    assert_eq!(
        e.to_string(),
        format!(
            "omnidoc: open url \"http://{addr}/none.html\": fetch http://{addr}/none.html: status 404: resource not found"
        )
    );
}
