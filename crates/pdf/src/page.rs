use std::collections::HashSet;
use std::sync::Arc;

use crate::document::Document;
use crate::error::{malformed, Error};
use crate::object::{number, Dict, Object};

/// A rectangle in default user space units (points).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rectangle {
    pub llx: f64,
    pub lly: f64,
    pub urx: f64,
    pub ury: f64,
}

impl Rectangle {
    pub fn width(&self) -> f64 {
        self.urx - self.llx
    }

    pub fn height(&self) -> f64 {
        self.ury - self.lly
    }
}

/// One page, with its inherited attributes resolved.
///
/// (The Go `Page` holds a pointer to its document. Here the methods that
/// need the document take it as an argument.)
#[derive(Debug, Clone)]
pub struct Page {
    dict: Arc<Dict>,
    pub media_box: Rectangle,
    pub crop_box: Rectangle,
    /// 0, 90, 180 or 270.
    pub rotate: i64,
    /// The inherited resource dictionary.
    pub resources: Arc<Dict>,
}

/// The attributes that a page inherits from its ancestors.
#[derive(Clone, Default)]
struct Inherited {
    media_box: Option<Rectangle>,
    crop_box: Option<Rectangle>,
    resources: Option<Arc<Dict>>,
    rotate: Option<i64>,
}

impl Document {
    /// Walks the page tree from the catalog and makes the flat page list.
    pub(crate) fn load_pages(&mut self) -> Result<(), Error> {
        let Some(root) = self.get_dict(self.trailer_get("Root")) else {
            return malformed("missing document catalog (/Root)");
        };
        let Some(pages_root) = self.get_dict(root.get("Pages")) else {
            return malformed("missing page tree (/Pages)");
        };
        let mut pages = Vec::new();
        self.walk_page_tree(
            &pages_root,
            Inherited::default(),
            0,
            &mut HashSet::new(),
            &mut pages,
        )?;
        if pages.is_empty() {
            return malformed("document has no pages");
        }
        self.pages = pages;
        Ok(())
    }

    /// `visited` holds the object numbers that this walk has entered. The
    /// depth limit alone does not stop the walk: a node whose `/Kids` point
    /// back at an earlier node fans out exponentially below the limit.
    fn walk_page_tree(
        &self,
        node: &Arc<Dict>,
        mut inh: Inherited,
        depth: usize,
        visited: &mut HashSet<i64>,
        pages: &mut Vec<Page>,
    ) -> Result<(), Error> {
        if depth > 64 {
            return malformed("page tree too deep (possible cycle)");
        }
        if let Some(mb) = self.rectangle(node.get("MediaBox")) {
            inh.media_box = Some(mb);
        }
        if let Some(cb) = self.rectangle(node.get("CropBox")) {
            inh.crop_box = Some(cb);
        }
        if let Some(res) = self.get_dict(node.get("Resources")) {
            inh.resources = Some(res);
        }
        if let Some(r) = self.get_int(node.get("Rotate")) {
            inh.rotate = Some(r);
        }

        let typ = self.get_name(node.get("Type"));
        let typ = typ.as_ref().map_or(&[][..], |t| t.as_bytes());
        match typ {
            b"Page" => pages.push(new_page(node, &inh)),
            b"Pages" | b"" => {
                // A `/Kids` array, also an empty one, makes the node a page
                // tree node (ISO 32000-1 7.7.3.2).
                let kids = self.get_array(node.get("Kids"));
                let Some(kids) = kids else {
                    // Some pages have no `/Type`. A node with no `/Kids`, and
                    // with content or a media box, is a page.
                    if typ.is_empty()
                        && (node.contains_key("Contents") || node.contains_key("MediaBox"))
                    {
                        pages.push(new_page(node, &inh));
                    }
                    return Ok(());
                };
                for kid in kids.iter() {
                    // Only a reference can reach a node two times.
                    if let Object::Reference(r) = kid {
                        if !visited.insert(r.number) {
                            continue;
                        }
                    }
                    if let Some(kd) = self.get_dict(Some(kid)) {
                        self.walk_page_tree(&kd, inh.clone(), depth + 1, visited, pages)?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Resolves to a rectangle (an array of 4 numbers), with the corners in
    /// order.
    fn rectangle(&self, o: Option<&Object>) -> Option<Rectangle> {
        let a = self.get_array(o).filter(|a| a.len() == 4)?;
        let mut v = [0.0; 4];
        for (slot, e) in v.iter_mut().zip(a.iter()) {
            *slot = number(&self.resolve(e))?;
        }
        let mut r = Rectangle {
            llx: v[0],
            lly: v[1],
            urx: v[2],
            ury: v[3],
        };
        if r.llx > r.urx {
            std::mem::swap(&mut r.llx, &mut r.urx);
        }
        if r.lly > r.ury {
            std::mem::swap(&mut r.lly, &mut r.ury);
        }
        Some(r)
    }
}

fn new_page(node: &Arc<Dict>, inh: &Inherited) -> Page {
    // The default media box is US Letter.
    let media_box = inh.media_box.unwrap_or(Rectangle {
        llx: 0.0,
        lly: 0.0,
        urx: 612.0,
        ury: 792.0,
    });
    Page {
        dict: node.clone(),
        media_box,
        crop_box: inh.crop_box.unwrap_or(media_box),
        rotate: inh.rotate.map_or(0, normalize_rotate),
        resources: inh.resources.clone().unwrap_or_default(),
    }
}

/// Reduces a `/Rotate` value to 0, 90, 180 or 270. A value that is not a
/// multiple of 90 goes to the nearest one.
fn normalize_rotate(r: i64) -> i64 {
    let r = r.rem_euclid(360);
    ((r + 45) / 90 % 4) * 90
}

impl Page {
    /// The dictionary of the page.
    pub fn dict(&self) -> &Arc<Dict> {
        &self.dict
    }

    /// The decoded content streams of the page, joined with a newline.
    ///
    /// A page with no `/Contents` entry, or with an empty array, is a blank
    /// page: no bytes and no error. A `/Contents` entry that is present and
    /// does not give a stream is an error: the document says that there is
    /// content and it cannot be read.
    pub fn content_bytes(&self, doc: &Document) -> Result<Vec<u8>, Error> {
        let Some(raw) = self.dict.get("Contents") else {
            return Ok(Vec::new());
        };
        let streams = match doc.resolve(raw) {
            Object::Stream(s) => vec![s],
            Object::Array(a) => {
                let streams: Vec<_> = a.iter().filter_map(|e| doc.get_stream(Some(e))).collect();
                if streams.is_empty() && !a.is_empty() {
                    return malformed("page /Contents array holds no readable streams");
                }
                streams
            }
            other => {
                return malformed(format!(
                    "page /Contents is {}, not a stream or array",
                    type_name(&other)
                ));
            }
        };
        let mut buf = Vec::new();
        for (i, s) in streams.iter().enumerate() {
            let (data, image_filter) = doc.decoded_stream(s).map_err(|e| match e {
                Error::Filter { source, .. } => Error::Filter {
                    context: format!("page content stream {i}"),
                    source,
                },
                other => other,
            })?;
            if image_filter.is_some() {
                return malformed(format!(
                    "page content stream {i} unexpectedly image-encoded"
                ));
            }
            if i > 0 {
                buf.push(b'\n');
            }
            buf.extend_from_slice(&data);
        }
        Ok(buf)
    }
}

fn type_name(o: &Object) -> &'static str {
    match o {
        Object::Null => "null",
        Object::Boolean(_) => "a boolean",
        Object::Integer(_) => "an integer",
        Object::Real(_) => "a real",
        Object::String(_) => "a string",
        Object::Name(_) => "a name",
        Object::Array(_) => "an array",
        Object::Dict(_) => "a dictionary",
        Object::Stream(_) => "a stream",
        Object::Reference(_) => "a reference",
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_rotate;
    use crate::Document;

    /// A PDF with the given objects 3 and 4 as the kids of the page tree
    /// root. The file has no cross-reference table, so the parser scans the
    /// objects.
    fn two_kids(kid3: &str, kid4: &str) -> Document {
        let text = format!(
            "%PDF-1.7\n\
             1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
             2 0 obj << /Type /Pages /Kids [3 0 R 4 0 R] /Count 1 >> endobj\n\
             3 0 obj {kid3} endobj\n\
             4 0 obj {kid4} endobj\n\
             trailer << /Root 1 0 R >>\n%%EOF\n"
        );
        Document::parse(text.into_bytes()).unwrap()
    }

    // Rule `pdf-empty-kids`.
    #[test]
    fn an_empty_kids_array_is_a_page_tree_node() {
        let page = "<< /Type /Page /MediaBox [0 0 100 100] >>";
        let doc = two_kids("<< /Kids [] /Contents 5 0 R /MediaBox [0 0 50 50] >>", page);
        assert_eq!(doc.page_count(), 1);
        assert_eq!(doc.pages()[0].media_box.urx, 100.0);
        // With no `/Kids` key, a node with no `/Type` and with content is
        // still a page.
        let doc = two_kids("<< /Contents 5 0 R /MediaBox [0 0 50 50] >>", page);
        assert_eq!(doc.page_count(), 2);
    }

    #[test]
    fn rotate() {
        for (input, want) in [
            (0, 0),
            (90, 90),
            (450, 90),
            (-90, 270),
            (44, 0),
            (45, 90),
            (315, 0),
            (-1, 0),
            (359, 0),
        ] {
            assert_eq!(normalize_rotate(input), want, "{input}");
        }
    }
}
