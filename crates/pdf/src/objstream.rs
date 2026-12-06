use std::sync::Arc;

use crate::document::{Document, XrefEntry};
use crate::error::{malformed, Error};
use crate::lexer::TokenKind;
use crate::object::{Object, Stream};
use crate::parser::ObjParser;

impl Document {
    /// The object at `index` in the object stream `stream_obj_num`.
    pub(crate) fn parse_object_from_stream(
        &self,
        stream_obj_num: i64,
        index: i64,
    ) -> Result<Object, Error> {
        let objects = self.load_obj_stream(stream_obj_num)?;
        match usize::try_from(index).ok().and_then(|i| objects.get(i)) {
            Some(obj) => Ok(obj.clone()),
            None => malformed(format!(
                "object stream index {index} out of range ({} objects)",
                objects.len()
            )),
        }
    }

    fn load_obj_stream(&self, num: i64) -> Result<Arc<Vec<Object>>, Error> {
        {
            let mut caches = self.lock();
            if let Some(objects) = caches.obj_streams.get(&num) {
                return Ok(objects.clone());
            }
            // The cycle here goes through the document, not the token stream
            // (load -> /N -> resolve -> load_object -> load), so the nesting
            // limit of the parser does not see it.
            if !caches.obj_streams_loading.insert(num) {
                return malformed(format!("object stream {num} refers to itself"));
            }
        }
        let result = self.decode_obj_stream(num);
        let mut caches = self.lock();
        caches.obj_streams_loading.remove(&num);
        let objects = Arc::new(result?);
        caches.obj_streams.insert(num, objects.clone());
        Ok(objects)
    }

    fn decode_obj_stream(&self, num: i64) -> Result<Vec<Object>, Error> {
        let Some(&XrefEntry::Offset(offset)) = self.xref.get(&num) else {
            return malformed(format!("object stream {num} not found"));
        };
        let (obj, gen) = self.parse_object_at_gen(offset, num);
        let Object::Stream(s) = obj else {
            return malformed(format!("object {num} is not a stream"));
        };
        // The container is an encrypted stream as each other stream is.
        // Decrypt its raw bytes before the filters.
        let decrypted;
        let s: &Stream = match &self.enc {
            Some(enc) => {
                decrypted = Stream {
                    dict: s.dict.clone(),
                    raw: enc.decrypt(num, gen, &s.raw).into_owned(),
                };
                &decrypted
            }
            None => &s,
        };

        let (data, image_filter) = self.decoded_stream(s).map_err(|e| match e {
            Error::Filter { source, .. } => Error::Filter {
                context: format!("decoding object stream {num}"),
                source,
            },
            other => other,
        })?;
        if image_filter.is_some() {
            return malformed(format!("object stream {num} uses image filter"));
        }
        let n = self.get_int(s.dict.get("N")).unwrap_or(0);
        let first = self.get_int(s.dict.get("First")).unwrap_or(0);
        parse_obj_stm_data(&data, n, first)
    }
}

/// Parses the header (N pairs "object-number offset") and the N objects that
/// follow from the byte offset `first`.
fn parse_obj_stm_data(data: &[u8], n: i64, first: i64) -> Result<Vec<Object>, Error> {
    if n <= 0 {
        return Ok(Vec::new());
    }
    // N comes from the file and sizes the lists, so check it against the
    // data before an allocation. A header entry is 4 bytes at least
    // ("0 0 ").
    if n > (data.len() / 4) as i64 {
        return malformed(format!(
            "object stream declares {n} objects, more than its {} bytes can hold",
            data.len()
        ));
    }
    let n = n as usize;
    let mut header = ObjParser::new(data);
    let mut offsets = Vec::with_capacity(n);
    for _ in 0..n {
        let mut integer = || header.take().ok().filter(|t| t.kind == TokenKind::Integer);
        let (Some(_number), Some(offset)) = (integer(), integer()) else {
            return malformed("malformed object stream header");
        };
        offsets.push(offset.int());
    }

    let len = data.len() as i64;
    let objects = (0..n)
        .map(|i| {
            // An offset whose sum with `first` overflows is out of the data.
            let Some(start) = first.checked_add(offsets[i]) else {
                return Object::Null;
            };
            // An object ends where the next one starts, so that the "N G R"
            // lookahead cannot read the bytes of the next object.
            let mut end = len;
            if let Some(next_start) = offsets.get(i + 1).and_then(|&n| first.checked_add(n)) {
                if next_start >= start && next_start <= len {
                    end = next_start;
                }
            }
            if start < 0 || start > len || start > end {
                return Object::Null;
            }
            ObjParser::new(&data[start as usize..end as usize])
                .parse_object()
                .unwrap_or(Object::Null)
        })
        .collect();
    Ok(objects)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn objects_by_offset() {
        let data = b"1 0 2 2 7 8";
        let objects = parse_obj_stm_data(data, 2, 8).unwrap();
        assert_eq!(objects, [Object::Integer(7), Object::Integer(8)]);
    }

    // Rule `no-go-int-wrap-pdf`: `/First` plus an offset does not wrap.
    #[test]
    fn offset_overflow_is_out_of_the_data() {
        let data = b"1 0 2 2 7 8";
        let objects = parse_obj_stm_data(data, 2, i64::MAX).unwrap();
        assert_eq!(objects, [Object::Null, Object::Null]);
    }
}
