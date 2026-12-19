//! Loads the resources that a document refers to (stylesheets, images,
//! fonts) from a reference.
//!
//! The loader trait, [`MapLoader`], [`DirLoader`], `data:` URLs, the URL
//! parser ([`url`]) and (with the feature `http`) [`HttpLoader`].

mod dataurl;
#[cfg(feature = "http")]
mod http;
pub mod proxy;
pub mod url;

use std::collections::HashMap;
use std::path::PathBuf;

pub use dataurl::load_data_url;
#[cfg(feature = "http")]
pub use http::{redact, FetchError, HttpLoader, Transport, DEFAULT_MAX_BYTES, REQUEST_TIMEOUT};

/// A resource: its bytes and its MIME type (empty if not known).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Resource {
    pub data: Vec<u8>,
    pub content_type: String,
}

/// A resource cannot be loaded. URLs in the variants are redacted (see
/// `redact`): they hold no user information, query or fragment.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LoadError {
    /// There is no resource with this reference, or the reference is not
    /// permitted.
    #[error("resource {0:?} not found")]
    NotFound(String),
    /// A `data:` URL that is not valid.
    #[error("invalid data URL")]
    DataUrl(#[source] DataUrlError),
    /// A reference with a scheme that the loader does not support.
    #[error("unsupported scheme {scheme:?} in {reference:?}")]
    Scheme { reference: String, scheme: String },
    /// A fetch with a status that is not 2xx.
    #[error("fetch {url}: status {status}")]
    Status { url: String, status: u16 },
    /// A response body larger than the limit.
    #[error("{url}: response larger than {limit} bytes")]
    TooLarge { url: String, limit: u64 },
    /// The resource is there and cannot be read.
    #[error("read {reference:?}")]
    Io {
        reference: String,
        #[source]
        source: std::io::Error,
    },
    /// A fetch that failed (a network error, a bad redirect).
    #[cfg(feature = "http")]
    #[error("fetch {url}")]
    Fetch {
        url: String,
        #[source]
        source: http::FetchError,
    },
    /// The body of a response that could not be read (a cut response).
    #[error("read {url}")]
    Body {
        url: String,
        #[source]
        source: std::io::Error,
    },
}

/// Why a `data:` URL is not valid.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DataUrlError {
    #[error("{0:?} is not a data URL")]
    NotDataUrl(String),
    #[error("missing comma")]
    NoComma,
    #[error("invalid base64 data")]
    Base64,
    #[error("invalid percent escape")]
    Escape,
}

impl LoadError {
    /// The resource is not there: the same for a local file and a remote
    /// resource (a status that is not 2xx, a body that is too large).
    pub fn is_not_found(&self) -> bool {
        matches!(
            self,
            LoadError::NotFound(_)
                | LoadError::DataUrl(_)
                | LoadError::Scheme { .. }
                | LoadError::Status { .. }
                | LoadError::TooLarge { .. }
        )
    }

    /// A response body larger than the limit.
    pub fn is_too_large(&self) -> bool {
        matches!(self, LoadError::TooLarge { .. })
    }
}

/// Gives the bytes of a reference: a path or a URL, relative to a base
/// that the loader has.
pub trait ResourceLoader: Send + Sync {
    fn load(&self, reference: &str) -> Result<Resource, LoadError>;
}

/// Resources in memory, by reference.
#[derive(Debug, Clone, Default)]
pub struct MapLoader(pub HashMap<String, Resource>);

impl ResourceLoader for MapLoader {
    fn load(&self, reference: &str) -> Result<Resource, LoadError> {
        self.0
            .get(reference)
            .cloned()
            .ok_or_else(|| LoadError::NotFound(reference.to_string()))
    }
}

/// Files below a base directory. A reference cannot leave the directory.
#[derive(Debug, Clone)]
pub struct DirLoader {
    pub base: PathBuf,
}

impl ResourceLoader for DirLoader {
    fn load(&self, reference: &str) -> Result<Resource, LoadError> {
        let not_found = || LoadError::NotFound(reference.to_string());
        let io = |source| LoadError::Io {
            reference: reference.to_string(),
            source,
        };
        // The containment test is on the absolute path of the base (rule
        // `dir-relative-base`). A test on a relative base as text fails: the
        // base `.` takes no reference (a cleaned relative path has no `./`
        // prefix), and the base `..` takes `../../x`, which is outside it.
        let base = std::path::absolute(&self.base).map_err(io)?;
        let base = separators(&base.to_string_lossy());
        let reference_path = separators(reference);
        let (volume, base) = split_volume(&base);
        let base = clean(base);
        let inside = |full: &str| {
            full == base || full.starts_with(&format!("{}/", base.trim_end_matches('/')))
        };
        let mut full = clean(&format!("{base}/{reference_path}"));
        if !inside(&full) {
            // A document below the base can refer to `../x`. Such a
            // reference is read from the base: the leading `../` parts are
            // removed.
            let mut trimmed = reference_path.as_str();
            while let Some(rest) = trimmed
                .strip_prefix("../")
                .or_else(|| trimmed.strip_prefix("..\\"))
            {
                trimmed = rest;
            }
            full = clean(&format!("{base}/{trimmed}"));
            if !inside(&full) {
                return Err(not_found());
            }
        }
        match std::fs::read(format!("{volume}{full}")) {
            Ok(data) => Ok(Resource {
                data,
                content_type: content_type_by_ext(reference).to_string(),
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(not_found()),
            Err(e) => Err(io(e)),
        }
    }
}

fn content_type_by_ext(reference: &str) -> &'static str {
    let name = reference.rsplit('/').next().unwrap_or(reference);
    match name
        .rfind('.')
        .map(|i| name[i..].to_ascii_lowercase())
        .as_deref()
    {
        Some(".css") => "text/css",
        Some(".html" | ".htm") => "text/html",
        // The SVG cache reads a resource as SVG only with this type.
        Some(".svg") => "image/svg+xml",
        _ => "",
    }
}

/// The path with `/` separators. On Windows `\` is also a separator; without
/// this change, `clean` does not see the `..` of `sub\..\..\x`, and the
/// read goes outside the base.
fn separators(path: &str) -> String {
    if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.to_string()
    }
}

/// On Windows, the volume of an absolute path with `/` separators (`C:` or
/// `//server/share`) and the rest, which starts with `/`. Elsewhere the
/// volume is empty.
fn split_volume(path: &str) -> (&str, &str) {
    if !cfg!(windows) {
        return ("", path);
    }
    let b = path.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        return path.split_at(2);
    }
    if let Some(rest) = path.strip_prefix("//") {
        let end = rest
            .match_indices('/')
            .nth(1)
            .map_or(path.len(), |(i, _)| i + 2);
        return path.split_at(end);
    }
    ("", path)
}

/// The shortest form of a path with `/` separators: no `.` element, no
/// inner `..` element, no repeated or trailing separator. The path is not
/// read.
fn clean(path: &str) -> String {
    let rooted = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => match parts.last() {
                Some(&last) if last != ".." => {
                    parts.pop();
                }
                // `..` above the root is dropped; in a relative path it
                // stays.
                _ if rooted => {}
                _ => parts.push(".."),
            },
            _ => parts.push(part),
        }
    }
    match (rooted, parts.is_empty()) {
        (true, _) => format!("/{}", parts.join("/")),
        (false, true) => ".".to_string(),
        (false, false) => parts.join("/"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_paths() {
        for (path, want) in [
            ("", "."),
            ("a/b/../c/./d//", "a/c/d"),
            ("/a/../../b", "/b"),
            ("../../a", "../../a"),
            ("a/../..", ".."),
            ("/", "/"),
            ("./", "."),
            ("a/..", "."),
        ] {
            assert_eq!(clean(path), want, "{path}");
        }
    }

    #[test]
    fn map_loader() {
        let mut m = MapLoader::default();
        m.0.insert(
            "a.css".into(),
            Resource {
                data: b"p{}".to_vec(),
                content_type: "text/css".into(),
            },
        );
        assert_eq!(m.load("a.css").unwrap().data, b"p{}");
        assert!(m.load("b.css").unwrap_err().is_not_found());
    }

    #[test]
    fn dir_loader() {
        let dir =
            std::env::temp_dir().join(format!("omnidoc-resource-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("root/sub")).unwrap();
        std::fs::write(dir.join("root/a.CSS"), "a").unwrap();
        std::fs::write(dir.join("root/sub/b.html"), "b").unwrap();
        std::fs::write(dir.join("root/c.Svg"), "c").unwrap();
        std::fs::write(dir.join("secret.txt"), "s").unwrap();
        let loader = DirLoader {
            base: dir.join("root"),
        };
        let a = loader.load("a.CSS").unwrap();
        assert_eq!(
            (a.data.as_slice(), a.content_type.as_str()),
            (&b"a"[..], "text/css")
        );
        assert_eq!(loader.load("sub/b.html").unwrap().content_type, "text/html");
        assert_eq!(loader.load("c.Svg").unwrap().content_type, "image/svg+xml");
        assert_eq!(loader.load("sub/../a.CSS").unwrap().data, b"a");
        // A reference above the base is read from the base.
        assert_eq!(loader.load("../a.CSS").unwrap().data, b"a");
        assert_eq!(loader.load("../../sub/b.html").unwrap().data, b"b");
        assert!(loader.load("../secret.txt").unwrap_err().is_not_found());
        assert!(loader
            .load("sub/../../secret.txt")
            .unwrap_err()
            .is_not_found());
        // On Windows `\` is a separator, and the same limits apply.
        #[cfg(windows)]
        {
            assert_eq!(loader.load("sub\\..\\a.CSS").unwrap().data, b"a");
            assert_eq!(loader.load("..\\..\\sub\\b.html").unwrap().data, b"b");
            assert!(loader
                .load("sub\\..\\..\\secret.txt")
                .unwrap_err()
                .is_not_found());
            assert!(loader.load("..\\secret.txt").unwrap_err().is_not_found());
        }
        assert!(loader.load("missing.css").unwrap_err().is_not_found());
        assert!(!loader.load("sub").unwrap_err().is_not_found());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
