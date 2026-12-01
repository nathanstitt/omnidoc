use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use crate::crypt::Encrypter;
use crate::error::Error;
use crate::object::{Dict, Object};
use crate::page::Page;

/// Where an object is: at a byte offset in the file, or in an object stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum XrefEntry {
    Offset(i64),
    InStream { stream_obj: i64, index: i64 },
}

/// The caches that object resolution fills. A `Document` is read-only to its
/// callers, but resolution memoizes, so the caches have a lock.
#[derive(Debug, Default)]
pub(crate) struct Caches {
    /// Resolved top-level objects, by number.
    pub objects: HashMap<i64, Object>,
    /// Decoded object streams, by number.
    pub obj_streams: HashMap<i64, Arc<Vec<Object>>>,
    /// The object streams that are being decoded now. A stream whose own
    /// dictionary refers back into it is refused; it would recurse with no
    /// end.
    pub obj_streams_loading: HashSet<i64>,
}

/// A parsed PDF. After [`Document::parse`] returns it is read-only and safe
/// for concurrent use.
#[derive(Debug)]
pub struct Document {
    pub(crate) data: Vec<u8>,
    pub(crate) xref: HashMap<i64, XrefEntry>,
    pub(crate) trailer: Option<Arc<Dict>>,
    pub(crate) caches: Mutex<Caches>,
    /// The Standard security handler state; `None` if the document is not
    /// encrypted.
    pub(crate) enc: Option<Encrypter>,
    pub(crate) pages: Vec<Page>,
    pub(crate) max_decoded_size: u64,
}

impl Document {
    /// A document with no objects and no pages. Each reference resolves to
    /// `Null`. It is for code that takes a document and gets direct objects
    /// only (Go passes a nil document there).
    pub fn empty() -> Document {
        Document {
            data: Vec::new(),
            xref: HashMap::new(),
            trailer: None,
            caches: Mutex::default(),
            enc: None,
            pages: Vec::new(),
            max_decoded_size: omnidoc_filter::MAX_DECODED_SIZE,
        }
    }

    /// Reads and parses a PDF file.
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Document, Error> {
        Document::parse(std::fs::read(path)?)
    }

    /// Parses a PDF from memory.
    pub fn parse(data: Vec<u8>) -> Result<Document, Error> {
        Document::parse_with_limit(data, omnidoc_filter::MAX_DECODED_SIZE)
    }

    /// As [`Document::parse`], with a limit on the decoded size of each
    /// stream. (Go has the limit in a package variable of the filter package
    /// that a test hook changes.)
    pub fn parse_with_limit(data: Vec<u8>, max_decoded_size: u64) -> Result<Document, Error> {
        let mut d = Document {
            data,
            xref: HashMap::new(),
            trailer: None,
            caches: Mutex::default(),
            enc: None,
            pages: Vec::new(),
            max_decoded_size,
        };
        if let Err(err) = d.read_xref() {
            // Many real PDFs have a broken cross-reference table: scan the
            // file for "N G obj".
            if let Err(rebuild_err) = d.rebuild_xref() {
                return Err(annotate(
                    err,
                    format!("xref rebuild also failed: {rebuild_err}"),
                ));
            }
        }
        if d.trailer.is_none() {
            d.rebuild_xref()
                .map_err(|e| annotate(e, "no trailer found".into()))?;
        }
        d.enc = d.setup_encryption()?;
        if let Err(err) = d.load_pages() {
            // The cross-reference possibly has stale offsets. Rebuild and
            // try one more time.
            if d.retry_with_rebuild().is_err() {
                return Err(err);
            }
        }
        Ok(d)
    }

    /// Clears the cached state, rebuilds the cross-reference by a scan of the
    /// file, and walks the page tree again.
    fn retry_with_rebuild(&mut self) -> Result<(), Error> {
        self.xref.clear();
        *self.lock() = Caches::default();
        self.trailer = None;
        self.pages.clear();
        self.rebuild_xref()?;
        self.load_pages()
    }

    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, Caches> {
        // The caches hold only complete values, so a panic in another thread
        // does not leave them in a bad state.
        self.caches
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// The page at a zero-based index.
    pub fn page(&self, index: usize) -> Option<&Page> {
        self.pages.get(index)
    }

    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    /// The trailer dictionary.
    pub fn trailer(&self) -> Option<&Arc<Dict>> {
        self.trailer.as_ref()
    }

    pub(crate) fn trailer_get(&self, key: &str) -> Option<&Object> {
        self.trailer.as_ref().and_then(|t| t.get(key))
    }
}

/// Adds context to the message of an error and keeps its class.
fn annotate(err: Error, note: String) -> Error {
    match err {
        Error::Malformed(m) => Error::Malformed(format!("{m} ({note})")),
        other => other,
    }
}
