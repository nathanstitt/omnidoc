use std::borrow::Cow;
use std::sync::Arc;

use omnidoc_filter::{CcittParams, Params, Stage};

use crate::document::{Document, XrefEntry};
use crate::error::{Error, FilterSite};
use crate::object::{int_value, Dict, Name, Object, Stream};
use crate::parser::ObjParser;

impl Document {
    /// Follows indirect references to a direct object. A direct object comes
    /// back unchanged. A missing object, and a chain of more than 32
    /// references, is `Null`.
    pub fn resolve(&self, o: &Object) -> Object {
        let mut o = o.clone();
        for _ in 0..32 {
            let Object::Reference(r) = o else { return o };
            o = self.load_object(r.number);
        }
        Object::Null
    }

    /// Resolves the value of a dictionary key. An absent key stays `None`.
    pub fn resolve_opt(&self, o: Option<&Object>) -> Option<Object> {
        o.map(|o| self.resolve(o))
    }

    /// The top-level object with the given number. It is parsed on the first
    /// access and cached.
    pub(crate) fn load_object(&self, num: i64) -> Object {
        if let Some(obj) = self.lock().objects.get(&num) {
            return obj.clone();
        }
        let Some(&entry) = self.xref.get(&num) else {
            return Object::Null;
        };
        let obj = self.parse_xref_object(num, entry);
        self.lock().objects.insert(num, obj.clone());
        obj
    }

    fn parse_xref_object(&self, num: i64, entry: XrefEntry) -> Object {
        match entry {
            // An object in an object stream is plaintext: the container
            // stream is decrypted as a unit when it is loaded.
            XrefEntry::InStream { stream_obj, index } => self
                .parse_object_from_stream(stream_obj, index)
                .unwrap_or(Object::Null),
            XrefEntry::Offset(offset) => {
                let (obj, gen) = self.parse_object_at_gen(offset, num);
                match &self.enc {
                    Some(enc) => enc.decrypt_object(obj, num, gen),
                    None => obj,
                }
            }
        }
    }

    /// Parses the indirect object `N G obj <object> endobj` at an offset.
    pub(crate) fn parse_object_at(&self, offset: i64, want_num: i64) -> Object {
        self.parse_object_at_gen(offset, want_num).0
    }

    /// As `parse_object_at`, and also gives the generation number (the
    /// decryption key of an object needs it).
    ///
    /// If `want_num` is 0 or more, the object at the offset must have that
    /// number. A stale offset must give `Null`, not the object next to it.
    pub(crate) fn parse_object_at_gen(&self, offset: i64, want_num: i64) -> (Object, i64) {
        const MISSING: (Object, i64) = (Object::Null, 0);
        let src = usize::try_from(offset)
            .ok()
            .and_then(|o| self.data.get(o..))
            .filter(|s| !s.is_empty());
        let Some(src) = src else { return MISSING };
        let mut p = ObjParser::new(src);
        let (Ok(t1), Ok(t2), Ok(t3)) = (p.take(), p.take(), p.take()) else {
            return MISSING;
        };
        use crate::lexer::TokenKind::Integer;
        if t1.kind != Integer || t2.kind != Integer || !t3.is_keyword("obj") {
            return MISSING;
        }
        if want_num >= 0 && t1.int() != want_num {
            return MISSING;
        }
        match p.parse_object() {
            Ok(obj) => (obj, t2.int()),
            Err(_) => MISSING,
        }
    }

    /// Resolves to a dictionary (or the dictionary of a stream).
    pub fn get_dict(&self, o: Option<&Object>) -> Option<Arc<Dict>> {
        match self.resolve_opt(o)? {
            Object::Dict(d) => Some(d),
            Object::Stream(s) => Some(s.dict.clone()),
            _ => None,
        }
    }

    pub fn get_name(&self, o: Option<&Object>) -> Option<Name> {
        match self.resolve_opt(o)? {
            Object::Name(n) => Some(n),
            _ => None,
        }
    }

    /// Resolves to an integer (a real is truncated).
    pub fn get_int(&self, o: Option<&Object>) -> Option<i64> {
        int_value(&self.resolve_opt(o)?)
    }

    pub fn get_array(&self, o: Option<&Object>) -> Option<Arc<Vec<Object>>> {
        match self.resolve_opt(o)? {
            Object::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn get_stream(&self, o: Option<&Object>) -> Option<Arc<Stream>> {
        match self.resolve_opt(o)? {
            Object::Stream(s) => Some(s),
            _ => None,
        }
    }

    fn get_bool(&self, o: Option<&Object>) -> Option<bool> {
        match self.resolve_opt(o)? {
            Object::Boolean(b) => Some(b),
            _ => None,
        }
    }

    /// The decoded bytes of a stream. An image filter (for example
    /// `DCTDecode`) is not decoded: the bytes before that filter come back
    /// with the name of the filter.
    pub fn decoded_stream<'a>(
        &self,
        s: &'a Stream,
    ) -> Result<(Cow<'a, [u8]>, Option<String>), Error> {
        let (stages, image_filter) = self.filter_stages(&s.dict);
        let out = omnidoc_filter::decode_with_limit(&s.raw, &stages, self.max_decoded_size)
            .map_err(|source| Error::Filter {
                site: FilterSite::Stream,
                source,
            })?;
        Ok((out, image_filter))
    }

    /// The filter chain of a stream dictionary. If the chain has an image
    /// filter, the stages stop before it and the filter name is the second
    /// value.
    pub(crate) fn filter_stages(&self, dict: &Dict) -> (Vec<Stage>, Option<String>) {
        let filters = self.filter_names(dict);
        let mut params = self.decode_parms(dict, filters.len()).into_iter();
        let mut stages = Vec::new();
        for name in filters {
            let name = String::from_utf8_lossy(name.as_bytes()).into_owned();
            let params = params.next().unwrap_or_default();
            if omnidoc_filter::is_image_filter(&name) {
                return (stages, Some(name));
            }
            stages.push(Stage { name, params });
        }
        (stages, None)
    }

    fn filter_names(&self, dict: &Dict) -> Vec<Name> {
        match self.resolve_opt(dict.get("Filter")) {
            Some(Object::Name(n)) => vec![n],
            Some(Object::Array(a)) => a.iter().filter_map(|e| self.get_name(Some(e))).collect(),
            _ => Vec::new(),
        }
    }

    fn decode_parms(&self, dict: &Dict, n: usize) -> Vec<Params> {
        let mut out = vec![Params::default(); n];
        // `/DP` is an abbreviation of inline images only (ISO 32000-1 Table
        // 92); the inline image path writes the keys out in full. A null
        // value is the same as an absent key (7.3.9).
        match self.resolve_opt(dict.get("DecodeParms")) {
            Some(Object::Dict(d)) => {
                if let Some(first) = out.first_mut() {
                    *first = self.params_from_dict(&d);
                }
            }
            Some(Object::Array(a)) => {
                for (slot, e) in out.iter_mut().zip(a.iter()) {
                    if let Some(pd) = self.get_dict(Some(e)) {
                        *slot = self.params_from_dict(&pd);
                    }
                }
            }
            _ => {}
        }
        out
    }

    fn params_from_dict(&self, pd: &Dict) -> Params {
        let int = |key: &str| self.get_int(pd.get(key));
        Params {
            // An explicit 0 is not the same as "not specified".
            predictor: int("Predictor"),
            colors: int("Colors"),
            bits_per_component: int("BitsPerComponent"),
            columns: int("Columns"),
            early_change: int("EarlyChange"),
            ccitt: self.ccitt_params(pd),
        }
    }

    /// The `CCITTFaxDecode` keys. `None` if the dictionary has none of them.
    fn ccitt_params(&self, pd: &Dict) -> Option<CcittParams> {
        let int = |key: &str| self.get_int(pd.get(key));
        let boolean = |key: &str| self.get_bool(pd.get(key));
        let (k, columns, rows) = (int("K"), int("Columns"), int("Rows"));
        let (black_is_1, align, end_of_block) = (
            boolean("BlackIs1"),
            boolean("EncodedByteAlign"),
            boolean("EndOfBlock"),
        );
        if k.is_none()
            && columns.is_none()
            && rows.is_none()
            && black_is_1.is_none()
            && align.is_none()
            && end_of_block.is_none()
        {
            return None;
        }
        Some(CcittParams {
            k: k.unwrap_or(0),
            columns: columns.unwrap_or(1728),
            rows: rows.unwrap_or(0),
            black_is_1: black_is_1.unwrap_or(false),
            encoded_byte_align: align.unwrap_or(false),
            end_of_block: end_of_block.unwrap_or(true),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ContentItem, ContentScanner};

    /// zlib of the PNG predictor rows `[0, 10]` and `[2, 5]` (one column).
    const ROWS_ZLIB: &[u8] = &[
        0x78, 0x01, 0x01, 0x04, 0x00, 0xfb, 0xff, 0x00, 0x0a, 0x02, 0x05, 0x00, 0x2b, 0x00, 0x12,
    ];

    fn decode(dict: &str) -> Vec<u8> {
        let Ok(Some(ContentItem::Operand(Object::Dict(dict)))) =
            ContentScanner::new(dict.as_bytes()).next_item()
        else {
            panic!("not a dictionary: {dict}");
        };
        let stream = Stream {
            dict,
            raw: ROWS_ZLIB.to_vec(),
        };
        let doc = Document::empty();
        doc.decoded_stream(&stream).unwrap().0.into_owned()
    }

    // Rule `pdf-null-decodeparms`.
    #[test]
    fn dp_is_not_a_stream_key() {
        let png = "<< /Predictor 12 >>";
        assert_eq!(
            decode(&format!("<< /Filter /FlateDecode /DecodeParms {png} >>")),
            [10, 15]
        );
        // `/DP` is the abbreviation of an inline image (ISO 32000-1 Table
        // 92); the inline image path writes it out in full first.
        for dict in [
            format!("<< /Filter /FlateDecode /DP {png} >>"),
            format!("<< /Filter /FlateDecode /DecodeParms null /DP {png} >>"),
            "<< /Filter /FlateDecode /DecodeParms null >>".to_string(),
        ] {
            assert_eq!(decode(&dict), [0, 10, 2, 5], "{dict}");
        }
    }

    // Rule `filter-abbreviations-inline-only`: `/Fl` is the abbreviation of
    // an inline image (ISO 32000-1 Table 93), not a stream filter.
    #[test]
    fn abbreviated_filter_is_not_a_stream_filter() {
        let Ok(Some(ContentItem::Operand(Object::Dict(dict)))) =
            ContentScanner::new(b"<< /Filter /Fl >>").next_item()
        else {
            panic!("not a dictionary");
        };
        let stream = Stream {
            dict,
            raw: ROWS_ZLIB.to_vec(),
        };
        assert!(Document::empty().decoded_stream(&stream).is_err());
    }
}
