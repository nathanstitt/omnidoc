//! Go `imageExporter`: the `data:` images of a document written to files,
//! for the `image_dir` option of the Markdown and HTML writers. A file is
//! named by the hash of its bytes, so the same picture has one file. When a
//! file cannot be written, the image stays inline and the failure is
//! logged.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use sha2::{Digest, Sha256};

pub(crate) struct ImageExporter {
    dir: PathBuf,
    reference: String,
    /// The directory was made.
    made: RefCell<bool>,
    /// A `data:` URL to the reference that was written for it.
    done: RefCell<HashMap<String, String>>,
}

impl ImageExporter {
    /// `None` when there is no `dir` (or it is empty). The reference is the
    /// last element of `dir` when there is none.
    pub(crate) fn new(dir: Option<&str>, reference: Option<&str>) -> Option<ImageExporter> {
        let dir = dir.filter(|d| !d.is_empty())?;
        let reference = reference
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| omnidoc_zip::path::base(dir))
            .to_string();
        Some(ImageExporter {
            dir: PathBuf::from(dir),
            reference: reference.trim_end_matches('/').to_string(),
            made: RefCell::new(false),
            done: RefCell::new(HashMap::new()),
        })
    }

    /// The reference for an image `src`; a `src` that is not a `data:` URL
    /// is kept.
    pub(crate) fn src(&self, src: &str) -> String {
        if !src.starts_with("data:") {
            return src.to_string();
        }
        if let Some(r) = self.done.borrow().get(src) {
            return r.clone();
        }
        let keep = |e: &dyn std::fmt::Display| {
            tracing::warn!("omnidoc: image export: {e}; keeping the inline image");
            src.to_string()
        };
        let res = match omnidoc_resource::load_data_url(src) {
            Ok(r) => r,
            Err(e) => return keep(&omnidoc_render::ErrorChain(&e)),
        };
        if !*self.made.borrow() {
            if let Err(e) = std::fs::create_dir_all(&self.dir) {
                return keep(&format_args!("create {:?}: {e}", self.dir));
            }
            *self.made.borrow_mut() = true;
        }
        let sum = Sha256::digest(&res.data);
        let hex: String = sum[..6].iter().map(|b| format!("{b:02x}")).collect();
        let name = format!("{hex}{}", extension(&res.content_type));
        let path = self.dir.join(&name);
        if let Err(e) = std::fs::write(&path, &res.data) {
            return keep(&format_args!("write {path:?}: {e}"));
        }
        let reference = omnidoc_zip::path::join(&[&self.reference, &name]);
        self.done
            .borrow_mut()
            .insert(src.to_string(), reference.clone());
        reference
    }
}

/// Go `imageExt`: the extension of an image type; `.img` when unknown.
fn extension(content_type: &str) -> &'static str {
    let media = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match media.as_str() {
        "image/png" => ".png",
        "image/jpeg" => ".jpg",
        "image/gif" => ".gif",
        "image/webp" => ".webp",
        "image/svg+xml" => ".svg",
        _ => ".img",
    }
}
