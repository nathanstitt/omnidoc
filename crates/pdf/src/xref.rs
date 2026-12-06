use std::collections::HashSet;
use std::sync::Arc;

use crate::document::{Document, XrefEntry};
use crate::error::{malformed, Error};
use crate::lexer::{is_whitespace, Lexer, TokenKind};
use crate::object::{int_value, int_value_opt, Dict, Object};
use crate::parser::{find, rfind, ObjParser};

/// One cross-reference section: the `/Prev` offset, the `/XRefStm` offset
/// (each -1 if absent) and the trailer dictionary.
type Section = (i64, i64, Option<Arc<Dict>>);

impl Document {
    /// Finds the last `startxref` and reads the cross-reference chain
    /// (tables and streams) through the `/Prev` and `/XRefStm` links. An
    /// entry that is already known is not replaced, so the later sections
    /// have priority.
    pub(crate) fn read_xref(&mut self) -> Result<(), Error> {
        let mut off = self.find_start_xref()?;
        let mut seen = HashSet::new();
        while off >= 0 {
            if !seen.insert(off) {
                break; // a cycle
            }
            let (prev, xref_stm, trailer) = self.read_xref_section(off)?;
            if self.trailer.is_none() {
                self.trailer = trailer;
            }
            // A hybrid-reference file points to a cross-reference stream.
            if xref_stm >= 0
                && !seen.contains(&xref_stm)
                && self.read_xref_section(xref_stm).is_ok()
            {
                seen.insert(xref_stm);
            }
            off = prev;
        }
        if self.xref.is_empty() {
            return malformed("empty cross-reference table");
        }
        Ok(())
    }

    /// Finds the last `startxref` in the tail of the file and returns the
    /// offset that it gives.
    fn find_start_xref(&self) -> Result<i64, Error> {
        const TAIL_WINDOW: usize = 2048;
        const KEYWORD: &[u8] = b"startxref";
        let tail = &self.data[self.data.len().saturating_sub(TAIL_WINDOW)..];
        let Some(idx) = rfind(tail, KEYWORD) else {
            return malformed("startxref not found");
        };
        let rest = &tail[idx + KEYWORD.len()..];
        let rest = &rest[rest.iter().take_while(|&&b| is_whitespace(b)).count()..];
        let digits = &rest[..rest.iter().take_while(|b| b.is_ascii_digit()).count()];
        if digits.is_empty() {
            return malformed("malformed startxref");
        }
        // The slice is ASCII digits, so the only parse error is overflow.
        let Some(off) = std::str::from_utf8(digits)
            .ok()
            .and_then(|s| s.parse::<i64>().ok())
        else {
            return malformed("bad startxref offset");
        };
        if off >= self.data.len() as i64 {
            return malformed(format!("startxref offset {off} out of range"));
        }
        Ok(off)
    }

    fn read_xref_section(&mut self, off: i64) -> Result<Section, Error> {
        let Some(rest) = usize::try_from(off)
            .ok()
            .and_then(|o| self.data.get(o..))
            .filter(|r| !r.is_empty())
        else {
            return malformed("xref offset out of range");
        };
        // A table starts with the keyword "xref"; all else is a stream.
        let skip = rest
            .iter()
            .take_while(|&&b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
            .count();
        if rest[skip..].starts_with(b"xref") {
            self.read_xref_table(off as usize)
        } else {
            self.read_xref_stream(off)
        }
    }

    /// Parses a `xref ... trailer << >>` section.
    fn read_xref_table(&mut self, off: usize) -> Result<Section, Error> {
        // The entries go into a local list first: the lexer borrows the data.
        let mut entries = Vec::new();
        let result = parse_xref_table(&self.data[off..], &mut entries);
        // Go adds each entry when it reads it, so the entries before an error
        // stay.
        for (num, offset) in entries {
            self.xref.entry(num).or_insert(XrefEntry::Offset(offset));
        }
        let trailer = result?;
        let prev = int_value_opt(trailer.get("Prev")).unwrap_or(-1);
        let xref_stm = int_value_opt(trailer.get("XRefStm")).unwrap_or(-1);
        Ok((prev, xref_stm, Some(trailer)))
    }

    /// Parses a cross-reference stream (PDF 1.5).
    fn read_xref_stream(&mut self, off: i64) -> Result<Section, Error> {
        let Object::Stream(s) = self.parse_object_at(off, -1) else {
            return malformed(format!("expected xref stream at offset {off}"));
        };
        let dict = &s.dict;
        let trailer = self.trailer.is_none().then(|| dict.clone());

        let w = self.get_array(dict.get("W")).filter(|w| w.len() == 3);
        let Some(w) = w else {
            return malformed("xref stream missing /W");
        };
        let (w0, w1, w2) = xref_widths(&w)?;
        let row_len = w0 + w1 + w2;

        let size = int_value_opt(dict.get("Size")).unwrap_or(0);
        let index = self.xref_stream_index(dict, size);

        let (stages, image_filter) = self.filter_stages(dict);
        if let Some(f) = image_filter {
            return malformed(format!("xref stream uses image filter {f}"));
        }
        let data = omnidoc_filter::decode_with_limit(&s.raw, &stages, self.max_decoded_size)
            .map_err(|source| Error::Filter {
                context: "decoding xref stream".into(),
                source,
            })?;

        self.parse_xref_stream_data(&data, &index, w0, w1, w2, row_len)?;

        let prev = int_value_opt(dict.get("Prev")).unwrap_or(-1);
        Ok((prev, -1, trailer))
    }

    /// The `/Index` pairs (first object, count). The default is the full
    /// table, `[0 Size]`.
    fn xref_stream_index(&self, dict: &Dict, size: i64) -> Vec<(i64, i64)> {
        match self
            .get_array(dict.get("Index"))
            .filter(|idx| !idx.is_empty())
        {
            None => vec![(0, size)],
            Some(idx) => idx
                .chunks_exact(2)
                .map(|p| (int_value(&p[0]).unwrap_or(0), int_value(&p[1]).unwrap_or(0)))
                .collect(),
        }
    }

    fn parse_xref_stream_data(
        &mut self,
        data: &[u8],
        index: &[(i64, i64)],
        w0: i64,
        w1: i64,
        w2: i64,
        row_len: i64,
    ) -> Result<(), Error> {
        let mut pos = 0usize;
        // A field is big-endian, of 0 to 8 bytes (see `xref_widths`).
        let read_field = |width: i64, pos: &mut usize| {
            let mut v = 0i64;
            for _ in 0..width {
                let Some(&b) = data.get(*pos) else { break };
                v = v << 8 | i64::from(b);
                *pos += 1;
            }
            v
        };
        for &(obj_start, count) in index {
            for k in 0..count {
                if (pos as i64).saturating_add(row_len) > data.len() as i64 {
                    return Ok(());
                }
                let Some(num) = obj_start.checked_add(k) else {
                    return malformed("xref stream /Index: object number overflows");
                };
                // The default type is 1 if the type field has no width.
                let typ = if w0 > 0 { read_field(w0, &mut pos) } else { 1 };
                let f2 = read_field(w1, &mut pos);
                let f3 = read_field(w2, &mut pos);
                let entry = match typ {
                    1 => XrefEntry::Offset(f2),
                    2 => XrefEntry::InStream {
                        stream_obj: f2,
                        index: f3,
                    },
                    _ => continue, // free or unknown
                };
                self.xref.entry(num).or_insert(entry);
            }
        }
        Ok(())
    }
}

/// The three field widths of an xref stream `/W` (ISO 32000-1 7.5.8.2). A
/// width is a byte count of 0 to 8 (a field above 8 bytes does not fit in
/// an offset), and the row is at least one byte.
fn xref_widths(w: &[Object]) -> Result<(i64, i64, i64), Error> {
    let width = |o: &Object| int_value(o).filter(|v| (0..=8).contains(v));
    match (width(&w[0]), width(&w[1]), width(&w[2])) {
        (Some(w0), Some(w1), Some(w2)) if w0 + w1 + w2 > 0 => Ok((w0, w1, w2)),
        _ => malformed("bad /W in xref stream"),
    }
}

/// Reads the subsections of a table into `entries` (object number, offset)
/// and returns the trailer dictionary.
fn parse_xref_table(src: &[u8], entries: &mut Vec<(i64, i64)>) -> Result<Arc<Dict>, Error> {
    let Some(pos) = find(src, b"xref") else {
        return malformed("xref keyword missing");
    };
    let mut lex = Lexer::new(src);
    lex.pos = pos + 4;
    loop {
        lex.skip_space();
        // A subsection header is "start count". The trailer follows the
        // keyword.
        let save = lex.pos;
        let t1 = lex.next_token()?;
        if t1.is_keyword("trailer") {
            break;
        }
        if t1.kind != TokenKind::Integer {
            lex.pos = save;
            break;
        }
        let t2 = lex
            .next_token()
            .ok()
            .filter(|t| t.kind == TokenKind::Integer);
        let Some(t2) = t2 else {
            return malformed("malformed xref subsection header");
        };
        let (start_obj, count) = (t1.int(), t2.int());
        // An entry is "offset generation type". Real files do not always
        // have the fixed 20-byte entry, so the three fields are read as
        // tokens.
        for k in 0..count {
            let mut field = |kind: TokenKind, what: &str| {
                lex.next_token()
                    .ok()
                    .filter(|t| t.kind == kind)
                    .ok_or_else(|| Error::Malformed(format!("malformed xref entry {what}")))
            };
            let offset = field(TokenKind::Integer, "offset")?;
            field(TokenKind::Integer, "generation")?;
            let typ = field(TokenKind::Keyword, "type")?;
            if typ.val.first() == Some(&b'n') {
                let Some(num) = start_obj.checked_add(k) else {
                    return malformed("xref subsection: object number overflows");
                };
                entries.push((num, offset.int()));
            }
        }
    }

    let trailer = ObjParser::new(&src[lex.pos..])
        .parse_object()
        .map_err(|e| Error::Malformed(format!("parsing trailer: {e}")))?;
    match trailer {
        Object::Dict(d) => Ok(d),
        _ => malformed("trailer is not a dictionary"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Rule `no-go-int-wrap-pdf`: object numbers and widths do not wrap.
    #[test]
    fn xref_table_object_number_overflow_is_an_error() {
        let src = b"xref\n9223372036854775807 2\n0000000009 00000 n \n0000000010 00000 n \ntrailer\n<< >>";
        assert!(parse_xref_table(src, &mut Vec::new()).is_err());
        let src = b"xref\n7 2\n0000000009 00000 n \n0000000010 00000 n \ntrailer\n<< >>";
        let mut entries = Vec::new();
        parse_xref_table(src, &mut entries).unwrap();
        assert_eq!(entries, [(7, 9), (8, 10)]);
    }

    #[test]
    fn xref_stream_widths() {
        let w = |a: [i64; 3]| a.map(Object::Integer);
        assert_eq!(xref_widths(&w([1, 2, 1])).unwrap(), (1, 2, 1));
        assert_eq!(xref_widths(&w([0, 8, 0])).unwrap(), (0, 8, 0));
        for bad in [[1, -1, 1], [1, 9, 1], [0, 0, 0], [i64::MAX, i64::MAX, 2]] {
            assert!(xref_widths(&w(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn xref_stream_object_number_overflow_is_an_error() {
        let mut doc = Document::empty();
        // Two rows of type 1: offsets 9 and 10, generation 0.
        let data = [1, 9, 0, 1, 10, 0];
        assert!(doc
            .parse_xref_stream_data(&data, &[(i64::MAX, 2)], 1, 1, 1, 3)
            .is_err());
        doc.parse_xref_stream_data(&data, &[(5, 2)], 1, 1, 1, 3)
            .unwrap();
        assert!(matches!(doc.xref.get(&6), Some(XrefEntry::Offset(10))));
    }
}
