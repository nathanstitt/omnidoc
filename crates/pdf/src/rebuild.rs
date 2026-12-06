use std::sync::Arc;

use crate::document::{Document, XrefEntry};
use crate::error::{malformed, Error};
use crate::lexer::is_whitespace;
use crate::object::{Dict, Name, Object, Reference};
use crate::parser::{find, rfind, ObjParser};

impl Document {
    /// The fallback for a missing or broken cross-reference: scans the file
    /// for `N G obj` markers and the trailer.
    pub(crate) fn rebuild_xref(&mut self) -> Result<(), Error> {
        let data = &self.data;
        let mut i = 0;
        while i + 3 <= data.len() {
            let Some(idx) = find(&data[i..], b"obj") else {
                break;
            };
            let pos = i + idx;
            i = pos + 3;
            // Whitespace must be before "obj", so that "endobj" and words
            // that contain "obj" do not match.
            if pos == 0 || !is_whitespace(data[pos - 1]) {
                continue;
            }
            if let Some((num, start)) = read_obj_header_backward(data, pos) {
                self.xref.insert(num, XrefEntry::Offset(start as i64));
            }
        }

        self.find_trailer_for_rebuild()?;
        if self.xref.is_empty() {
            return malformed("rebuild found no objects");
        }
        Ok(())
    }

    /// Uses the last `trailer` dictionary if it has a `/Root`. If not, makes
    /// a trailer that points at a catalog object.
    fn find_trailer_for_rebuild(&mut self) -> Result<(), Error> {
        const KEYWORD: &[u8] = b"trailer";
        if let Some(idx) = rfind(&self.data, KEYWORD) {
            let parsed = ObjParser::new(&self.data[idx + KEYWORD.len()..]).parse_object();
            if let Ok(Object::Dict(td)) = parsed {
                if td.contains_key("Root") {
                    self.trailer = Some(td);
                    return Ok(());
                }
            }
        }
        // Go ranges over a map here, so with two catalogs its choice is
        // random. This takes the catalog with the lowest object number.
        let mut numbers: Vec<i64> = self.xref.keys().copied().collect();
        numbers.sort_unstable();
        for num in numbers {
            let Object::Dict(dict) = self.load_object(num) else {
                continue;
            };
            if matches!(dict.get("Type"), Some(Object::Name(t)) if t == "Catalog") {
                let root = Object::Reference(Reference {
                    number: num,
                    generation: 0,
                });
                let trailer: Dict = [(Name::from("Root"), root)].into_iter().collect();
                self.trailer = Some(Arc::new(trailer));
                return Ok(());
            }
        }
        malformed("no trailer or catalog found during rebuild")
    }
}

/// Reads `N G` backward from the `obj` at `obj_pos`. Gives the object number
/// and the offset where the number starts.
fn read_obj_header_backward(data: &[u8], obj_pos: usize) -> Option<(i64, usize)> {
    let back = |mut j: usize, pred: fn(u8) -> bool| {
        while j > 0 && pred(data[j - 1]) {
            j -= 1;
        }
        j
    };
    let digit = |b: u8| b.is_ascii_digit();
    let gen_end = back(obj_pos, is_whitespace);
    let gen_start = back(gen_end, digit);
    let num_end = back(gen_start, is_whitespace);
    let num_start = back(num_end, digit);
    if gen_start == gen_end || num_start == num_end {
        return None;
    }
    // The slices are ASCII digits, so a parse error is overflow. Go rejects
    // the header if the number or the generation overflows.
    let parse = |s: &[u8]| std::str::from_utf8(s).ok()?.parse::<i64>().ok();
    parse(&data[gen_start..gen_end])?;
    Some((parse(&data[num_start..num_end])?, num_start))
}
