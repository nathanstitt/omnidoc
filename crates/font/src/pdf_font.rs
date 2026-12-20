//! PDF fonts: a font dictionary to a glyph source.

use std::collections::HashMap;
use std::sync::Arc;

use omnidoc_content::{FontStyle, Glyph, GlyphSource};
use omnidoc_pdf::{int_value, number, Dict, Document, Object};

use crate::encoding::{glyph_name_to_rune, rune_to_glyph_name, BaseEncoding};
use crate::sfnt::{
    signature, with_cmap, SIG_OTTO, SIG_TRUE, SIG_TRUETYPE, SIG_TTCF, SIG_WOFF, SIG_WOFF2,
};
use crate::standard;
use crate::tounicode::{parse_to_unicode, UnicodeMap};
use crate::{Program, ProgramKind};

/// A PDF font cannot be made. Callers branch on the variant.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FontError {
    /// The `/Subtype` is not supported (Type 3, or a Type 0 font with no
    /// descendant).
    #[error("unsupported font subtype {0:?}")]
    UnsupportedFontType(String),
    /// The embedded font program cannot be read.
    #[error("unsupported embedded font program")]
    UnsupportedFontProgram,
    /// The Type 0 `/Encoding` is not `Identity-H` or `Identity-V`.
    #[error("unsupported Type 0 CMap (only Identity-H and Identity-V)")]
    UnsupportedCMap,
    /// The font has no embedded program, and no substitute is available.
    #[error("no embedded font program (FontFile2 or FontFile3)")]
    NoEmbeddedProgram,
}

impl From<crate::UnsupportedFontProgram> for FontError {
    fn from(_: crate::UnsupportedFontProgram) -> Self {
        FontError::UnsupportedFontProgram
    }
}

/// A source of font files for fonts that are not embedded (system fonts, or
/// a directory of fonts).
pub trait Provider: Send + Sync {
    /// The bytes of a font file (SFNT, CFF or Type 1) for a family and style.
    fn load_styled(&self, family: &str, bold: bool, italic: bool) -> Option<Vec<u8>>;
}

const FONT_FLAG_SYMBOLIC: i64 = 1 << 2;
const FONT_FLAG_ITALIC: i64 = 1 << 6;
const FONT_FLAG_FORCE_BOLD: i64 = 1 << 18;

/// Makes the glyph source of a font dictionary.
///
/// A simple font (`TrueType`, `Type1`, `MMType1`) with no embedded program
/// gets a face from `provider`, or a bundled substitute.
pub fn new(
    doc: &Document,
    font_dict: &Dict,
    provider: Option<&dyn Provider>,
) -> Result<Arc<dyn GlyphSource>, FontError> {
    let (font, warnings) = new_with_warnings(doc, font_dict, provider);
    for message in warnings {
        tracing::warn!("{message}");
    }
    font
}

/// As [`new`], with the warnings returned, in order, instead of logged. A
/// caller that keeps the font and gives it again can log them again, so
/// that the log does not depend on the cache.
pub fn new_with_warnings(
    doc: &Document,
    font_dict: &Dict,
    provider: Option<&dyn Provider>,
) -> (Result<Arc<dyn GlyphSource>, FontError>, Vec<String>) {
    let mut warnings = Vec::new();
    let font = make(doc, font_dict, provider, &mut warnings);
    (font, warnings)
}

fn make(
    doc: &Document,
    font_dict: &Dict,
    provider: Option<&dyn Provider>,
    warnings: &mut Vec<String>,
) -> Result<Arc<dyn GlyphSource>, FontError> {
    let subtype = doc.get_name(font_dict.get("Subtype")).unwrap_or_default();
    match subtype.as_bytes() {
        b"TrueType" | b"Type1" | b"MMType1" => {
            let program = match embedded_simple_program(doc, font_dict) {
                Err(FontError::NoEmbeddedProgram) => {
                    standard_substitute_program(doc, font_dict, provider, warnings)?
                }
                other => other?,
            };
            Ok(Arc::new(SimpleFont::new(doc, font_dict, program)))
        }
        b"Type0" => Ok(Arc::new(Type0Font::new(doc, font_dict)?)),
        _ => Err(FontError::UnsupportedFontType(subtype.to_string())),
    }
}

/// The decoded bytes of a font file stream, and the stream dictionary.
type FontFile = (Vec<u8>, Arc<Dict>);

/// The decoded bytes of a font file stream of a descriptor.
fn font_file(doc: &Document, desc: &Dict, key: &str) -> Option<Result<FontFile, FontError>> {
    let stream = doc.get_stream(desc.get(key))?;
    Some(match doc.decoded_stream(&stream) {
        Ok((data, _)) => Ok((data.into_owned(), stream.dict.clone())),
        Err(_) => Err(FontError::UnsupportedFontProgram),
    })
}

/// `FontFile2` (TrueType) or `FontFile3` (OpenType, or a bare CFF table).
fn embedded_sfnt_or_cff(doc: &Document, desc: &Dict) -> Option<Result<Program, FontError>> {
    if let Some(file) = font_file(doc, desc, "FontFile2") {
        return Some(
            file.and_then(|(b, _)| Ok(Program::parse(&with_cmap(&b), ProgramKind::TrueType)?)),
        );
    }
    let file = font_file(doc, desc, "FontFile3")?;
    Some(file.and_then(|(b, dict)| {
        if doc
            .get_name(dict.get("Subtype"))
            .is_some_and(|s| s == "OpenType")
        {
            Ok(Program::parse(&with_cmap(&b), ProgramKind::TrueType)?)
        } else {
            Ok(Program::parse(&b, ProgramKind::Cff)?)
        }
    }))
}

fn embedded_simple_program(doc: &Document, font_dict: &Dict) -> Result<Program, FontError> {
    let desc = doc
        .get_dict(font_dict.get("FontDescriptor"))
        .ok_or(FontError::NoEmbeddedProgram)?;
    if let Some(program) = embedded_sfnt_or_cff(doc, &desc) {
        return program;
    }
    match font_file(doc, &desc, "FontFile") {
        Some(file) => Ok(Program::parse(&file?.0, ProgramKind::Type1)?),
        None => Err(FontError::NoEmbeddedProgram),
    }
}

/// The program for a font that is not embedded: a face from the provider,
/// or the bundled substitute for the base font name.
fn standard_substitute_program(
    doc: &Document,
    font_dict: &Dict,
    provider: Option<&dyn Provider>,
    warnings: &mut Vec<String>,
) -> Result<Program, FontError> {
    let mut log = |message: String| warnings.push(message);
    let name = doc
        .get_name(font_dict.get("BaseFont"))
        .unwrap_or_default()
        .to_string();
    let flags = doc
        .get_dict(font_dict.get("FontDescriptor"))
        .and_then(|d| doc.get_int(d.get("Flags")))
        .unwrap_or(0);
    let FontStyle { bold, italic } = name_and_flags_style(&name, flags);
    let family = strip_style_suffix(&name);

    if let Some(data) = provider.and_then(|p| p.load_styled(family, bold, italic)) {
        match parse_provider_program(&data) {
            Ok(program) => {
                log(format!("font: using provider face for non-embedded base font {name:?} (family {family:?} bold={bold} italic={italic})"));
                return Ok(program);
            }
            Err(e) => log(format!(
                "font: provider face for {family:?} (bold={bold} italic={italic}) failed to parse: {e}; falling back to bundle"
            )),
        }
    }
    let Some(sub) = standard::lookup_styled(&name, bold, italic) else {
        if !name.is_empty() {
            log(format!(
                "font: no bundled substitute for non-embedded base font {name:?}; skipping"
            ));
        }
        return Err(FontError::NoEmbeddedProgram);
    };
    log(format!(
        "font: substituting bundled {} for non-embedded base font {name:?}",
        sub.name
    ));
    Ok(Program::parse(sub.data, sub.kind)?)
}

/// Parses a font file from a provider. The format comes from the first
/// bytes.
fn parse_provider_program(data: &[u8]) -> Result<Program, FontError> {
    match signature(data) {
        Some(SIG_TRUETYPE | SIG_TRUE | SIG_OTTO | SIG_TTCF) => {
            Ok(Program::parse(data, ProgramKind::TrueType)?)
        }
        // A provider can give a WOFF or WOFF2 file.
        Some(SIG_WOFF | SIG_WOFF2) => match crate::Face::load_sfnt(data) {
            Ok(face) => Ok(face.program().clone()),
            Err(_) => Err(FontError::UnsupportedFontProgram),
        },
        Some(_) if data[0] == 0x01 => Ok(Program::parse(data, ProgramKind::Cff)?),
        _ => Ok(Program::parse(data, ProgramKind::Type1)?),
    }
}

/// The style of a base font name (`Helvetica-BoldOblique`,
/// `Arial,Italic`) and of the descriptor flags ForceBold and Italic.
fn name_and_flags_style(base_font: &str, flags: i64) -> FontStyle {
    let canonical = standard::canonical(base_font);
    FontStyle {
        bold: canonical.contains("bold") || flags & FONT_FLAG_FORCE_BOLD != 0,
        italic: canonical.contains("italic")
            || canonical.contains("oblique")
            || flags & FONT_FLAG_ITALIC != 0,
    }
}

/// The style of a font for text extraction: the base font name and the
/// descriptor (ISO 32000-1 9.8.2: the flags, a `/FontWeight` of 600 or
/// more, an `/ItalicAngle` other than 0).
fn font_style(doc: &Document, base_font: &str, desc: Option<&Dict>) -> FontStyle {
    let desc_number = |key: &str| {
        desc.and_then(|d| doc.resolve_opt(d.get(key)))
            .as_ref()
            .and_then(number)
    };
    let flags = desc.and_then(|d| doc.get_int(d.get("Flags"))).unwrap_or(0);
    let style = name_and_flags_style(base_font, flags);
    FontStyle {
        bold: style.bold || desc_number("FontWeight").is_some_and(|w| w >= 600.0),
        italic: style.italic || desc_number("ItalicAngle").is_some_and(|a| a != 0.0),
    }
}

/// The name with no subset tag and no style suffix (`-Bold`, `,Italic`).
fn strip_style_suffix(base_font: &str) -> &str {
    let s = match base_font.find('+') {
        Some(6) => &base_font[7..],
        _ => base_font,
    };
    let Some(sep) = s.rfind(['-', ',']) else {
        return s;
    };
    let tail = s[sep + 1..].replace(' ', "").to_lowercase();
    match tail.as_str() {
        "bold" | "italic" | "oblique" | "bolditalic" | "boldoblique" | "italicbold"
        | "obliquebold" => &s[..sep],
        _ => s,
    }
}

/// A font with a one-byte code: `TrueType`, `Type1`, `MMType1`.
struct SimpleFont {
    program: Program,
    to_gid: [u32; 256],
    to_rune: [u32; 256],
    /// The width in em units, where `/Widths` has the code.
    width: [Option<f64>; 256],
    to_unicode: Option<UnicodeMap>,
    /// `/MissingWidth` in em units.
    missing: f64,
    style: FontStyle,
}

impl SimpleFont {
    fn new(doc: &Document, font_dict: &Dict, program: Program) -> Self {
        let desc = doc.get_dict(font_dict.get("FontDescriptor"));
        let desc_number = |key: &str| {
            desc.as_ref()
                .and_then(|d| doc.resolve_opt(d.get(key)))
                .as_ref()
                .and_then(number)
        };
        let symbolic = desc
            .as_ref()
            .and_then(|d| doc.get_int(d.get("Flags")))
            .is_some_and(|f| f & FONT_FLAG_SYMBOLIC != 0);
        // The font dictionary has no `/Encoding` key.
        let no_encoding = font_dict.get("Encoding").is_none();

        // The encoding: a base encoding, then `/Differences`.
        let mut base = BaseEncoding::WinAnsi;
        let mut differences = None;
        match doc.resolve_opt(font_dict.get("Encoding")) {
            Some(Object::Name(name)) => base = BaseEncoding::by_name(name.as_bytes()),
            Some(Object::Dict(enc)) => {
                if let Some(name) = doc.get_name(enc.get("BaseEncoding")) {
                    base = BaseEncoding::by_name(name.as_bytes());
                }
                differences = doc.get_array(enc.get("Differences"));
            }
            _ => {}
        }
        let mut to_rune: [u32; 256] = std::array::from_fn(|c| base.code_to_rune(c as u8));
        // The glyph name of each code, for the lookup by name.
        let mut to_name: [String; 256] =
            std::array::from_fn(|c| rune_to_glyph_name(to_rune[c]).to_string());
        let mut code: i64 = 0;
        for item in differences.iter().flat_map(|d| d.iter()) {
            match doc.resolve(item) {
                number @ (Object::Integer(_) | Object::Real(_)) => {
                    code = int_value(&number).unwrap_or(0)
                }
                Object::Name(name) => {
                    if let Ok(c) = usize::try_from(code) {
                        if c < 256 {
                            to_name[c] = name.to_string();
                            to_rune[c] = glyph_name_to_rune(&to_name[c]);
                        }
                    }
                    // A code above 255 is not used, so the count stops at
                    // the end of the range.
                    code = code.saturating_add(1);
                }
                _ => {}
            }
        }

        // The widths.
        let first = doc.get_int(font_dict.get("FirstChar")).unwrap_or(0);
        let mut width = [None; 256];
        for (i, w) in doc
            .get_array(font_dict.get("Widths"))
            .iter()
            .flat_map(|a| a.iter())
            .enumerate()
        {
            let code = first
                .checked_add(i as i64)
                .and_then(|c| usize::try_from(c).ok())
                .filter(|&c| c < 256);
            if let (Some(code), Some(w)) = (code, number(&doc.resolve(w))) {
                width[code] = Some(w / 1000.0);
            }
        }

        // The glyph of each code: by name, then by the character map; and,
        // for a symbolic font or a font with no encoding, by the raw code,
        // by the symbol range (U+F000 + code), and last the code as the
        // glyph index.
        let names = program.name_to_gid();
        let found = |gid: Option<u32>| gid.filter(|&g| g != 0);
        let to_gid = std::array::from_fn(|c| {
            let by_name = Some(&to_name[c])
                .filter(|n| !n.is_empty())
                .and_then(|n| found(names.get(n).copied()));
            let by_rune = || {
                Some(to_rune[c])
                    .filter(|&r| r != 0)
                    .and_then(|r| found(program.gid_for_rune(r)))
            };
            if let Some(gid) = by_name.or_else(by_rune) {
                return gid;
            }
            if !symbolic && !no_encoding {
                return 0;
            }
            let c = c as u32;
            found(program.gid_for_rune(c))
                .or_else(|| found(program.gid_for_rune(0xF000 + c)))
                .unwrap_or(if c < program.num_glyphs() { c } else { 0 })
        });

        let base_font = doc
            .get_name(font_dict.get("BaseFont"))
            .unwrap_or_default()
            .to_string();
        SimpleFont {
            to_unicode: parse_to_unicode(doc, font_dict),
            missing: desc_number("MissingWidth").map_or(0.0, |w| w / 1000.0),
            style: font_style(doc, &base_font, desc.as_deref()),
            program,
            to_gid,
            to_rune,
            width,
        }
    }
}

impl GlyphSource for SimpleFont {
    fn style(&self) -> FontStyle {
        self.style
    }

    fn decode_string(&self, s: &[u8]) -> Vec<Glyph> {
        s.iter()
            .map(|&c| {
                let i = usize::from(c);
                let gid = self.to_gid[i];
                let width = match self.width[i] {
                    Some(w) => w,
                    None if self.missing != 0.0 => self.missing,
                    None => self.program.advance_em(gid),
                };
                let (rune, more_runes) = match mapped(self.to_unicode.as_ref(), u32::from(c)) {
                    Some(text) => text,
                    None => (self.to_rune[i], Arc::default()),
                };
                Glyph {
                    code: u32::from(c),
                    width,
                    rune,
                    more_runes,
                    is_space: c == 0x20,
                    outline: self.program.outline(gid),
                }
            })
            .collect()
    }
}

/// The characters of a code in a `/ToUnicode` map: the first, and the
/// others.
fn mapped(map: Option<&UnicodeMap>, code: u32) -> Option<(u32, Arc<[u32]>)> {
    let (&first, rest) = map?.get(&code)?.split_first()?;
    Some((first, rest.into()))
}

/// A composite font with two-byte codes that are CIDs (`Identity-H`,
/// `Identity-V`).
struct Type0Font {
    program: Program,
    /// The default width in em units.
    default_width: f64,
    /// CID to width in em units.
    widths: HashMap<i64, f64>,
    to_unicode: Option<UnicodeMap>,
    cid_to_gid: CidToGid,
    style: FontStyle,
}

/// How a CID selects a glyph of the program.
enum CidToGid {
    /// The CID is the glyph id.
    Identity,
    /// A `/CIDToGIDMap` stream: the glyph id of each CID in two bytes.
    Stream(Vec<u8>),
    /// The charset of a CID-keyed CFF program of a `CIDFontType0`: the
    /// glyph id of each CID (ISO 32000-1, 9.7.4.2).
    Charset(Vec<u32>),
}

impl Type0Font {
    fn new(doc: &Document, font_dict: &Dict) -> Result<Self, FontError> {
        let encoding = doc.get_name(font_dict.get("Encoding"));
        if !encoding.is_some_and(|n| n == "Identity-H" || n == "Identity-V") {
            return Err(FontError::UnsupportedCMap);
        }
        let descendants = doc.get_array(font_dict.get("DescendantFonts"));
        let cid_font = descendants.as_ref().and_then(|a| doc.get_dict(a.first()));
        let Some(cid_font) = cid_font else {
            return Err(FontError::UnsupportedFontType("Type0".into()));
        };

        let desc = doc
            .get_dict(cid_font.get("FontDescriptor"))
            .ok_or(FontError::NoEmbeddedProgram)?;
        let program = embedded_sfnt_or_cff(doc, &desc).ok_or(FontError::NoEmbeddedProgram)??;

        let default_width = doc
            .resolve_opt(cid_font.get("DW"))
            .as_ref()
            .and_then(number)
            .map_or(1.0, |w| w / 1000.0);
        let w = doc.get_array(cid_font.get("W"));
        let stream = || {
            doc.get_stream(cid_font.get("CIDToGIDMap")).and_then(|s| {
                doc.decoded_stream(&s)
                    .ok()
                    .map(|(data, _)| data.into_owned())
            })
        };
        let is_type0 = doc
            .get_name(cid_font.get("Subtype"))
            .is_some_and(|s| s == "CIDFontType0");
        let cid_to_gid = cid_to_gid_for(is_type0, stream, || program.cff_cid_glyphs());
        // The base font name of the Type 0 font is the CIDFont name with
        // the CMap name after it.
        let base_font = doc
            .get_name(font_dict.get("BaseFont"))
            .unwrap_or_default()
            .to_string();
        Ok(Type0Font {
            program,
            default_width,
            widths: parse_cid_widths(doc, w.as_deref().map_or(&[], |w| w.as_slice())),
            to_unicode: parse_to_unicode(doc, font_dict),
            cid_to_gid,
            style: font_style(doc, &base_font, Some(&desc)),
        })
    }

    fn gid(&self, cid: u32) -> u32 {
        let gid = match &self.cid_to_gid {
            CidToGid::Identity => cid,
            CidToGid::Stream(map) => match map.get(2 * cid as usize..2 * cid as usize + 2) {
                Some(b) => u32::from(u16::from_be_bytes([b[0], b[1]])),
                None => 0,
            },
            CidToGid::Charset(glyphs) => glyphs.get(cid as usize).copied().unwrap_or(0),
        };
        if gid < self.program.num_glyphs() {
            gid
        } else {
            0
        }
    }
}

/// How a CIDFont maps a CID to a glyph (ISO 32000-1, 9.7.4.2 and Table
/// 117). A `CIDFontType0` (`is_type0`) takes the charset of its CID-keyed
/// CFF program, else the CID is the glyph id; its `/CIDToGIDMap` is not
/// read, as the map is for a `CIDFontType2` only. A `CIDFontType2` takes
/// its map stream, else the identity.
fn cid_to_gid_for(
    is_type0: bool,
    stream: impl FnOnce() -> Option<Vec<u8>>,
    charset: impl FnOnce() -> Option<Vec<u32>>,
) -> CidToGid {
    if is_type0 {
        return charset().map_or(CidToGid::Identity, CidToGid::Charset);
    }
    stream().map_or(CidToGid::Identity, CidToGid::Stream)
}

/// The `/W` array: `c [w1 w2 ...]` gives widths to consecutive CIDs from
/// `c`; `c_first c_last w` gives one width to a range.
fn parse_cid_widths(doc: &Document, w: &[Object]) -> HashMap<i64, f64> {
    const MAX_RANGE: i64 = 65536;
    let mut out = HashMap::new();
    let mut i = 0;
    while i < w.len() {
        let Some(c) = int_value(&doc.resolve(&w[i])) else {
            i += 1;
            continue;
        };
        if i + 1 >= w.len() {
            break;
        }
        // An empty array is not an array here, so it is read as the end of
        // a range.
        if let Some(arr) = doc.get_array(Some(&w[i + 1])).filter(|a| !a.is_empty()) {
            for (k, width) in arr.iter().enumerate() {
                let (Some(cid), Some(width)) =
                    (c.checked_add(k as i64), number(&doc.resolve(width)))
                else {
                    continue;
                };
                out.insert(cid, width / 1000.0);
            }
            i += 2;
            continue;
        }
        if i + 2 >= w.len() {
            break;
        }
        let last = int_value(&doc.resolve(&w[i + 1]));
        let width = number(&doc.resolve(&w[i + 2]));
        if let (Some(last), Some(width)) = (last, width) {
            if last >= c && last.checked_sub(c).is_some_and(|n| n <= MAX_RANGE) {
                for cid in c..=last {
                    out.insert(cid, width / 1000.0);
                }
            }
        }
        i += 3;
    }
    out
}

impl GlyphSource for Type0Font {
    fn style(&self) -> FontStyle {
        self.style
    }

    fn decode_string(&self, s: &[u8]) -> Vec<Glyph> {
        s.chunks_exact(2)
            .map(|pair| {
                let cid = u32::from(u16::from_be_bytes([pair[0], pair[1]]));
                // 0 if the font has no `/ToUnicode`.
                let (rune, more_runes) = mapped(self.to_unicode.as_ref(), cid).unwrap_or_default();
                Glyph {
                    code: cid,
                    width: self
                        .widths
                        .get(&i64::from(cid))
                        .copied()
                        .unwrap_or(self.default_width),
                    rune,
                    more_runes,
                    is_space: false,
                    outline: self.program.outline(self.gid(cid)),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_suffix() {
        assert_eq!(strip_style_suffix("Helvetica-Bold"), "Helvetica");
        assert_eq!(strip_style_suffix("ABCDEF+Arial,Bold Italic"), "Arial");
        assert_eq!(strip_style_suffix("Times-Roman"), "Times-Roman");
        assert_eq!(strip_style_suffix("AB+Arial-Bold"), "AB+Arial");
        assert_eq!(strip_style_suffix("Symbol"), "Symbol");
    }

    // ISO 32000-1 Table 117: `/CIDToGIDMap` is for a CIDFontType2 only. A
    // CIDFontType0 takes its glyphs from the charset of its CID-keyed CFF
    // program, also when it has a map stream.
    #[test]
    fn a_cid_to_gid_map_is_only_for_cid_font_type_2() {
        fn kind(map: CidToGid) -> &'static str {
            match map {
                CidToGid::Identity => "identity",
                CidToGid::Stream(_) => "stream",
                CidToGid::Charset(_) => "charset",
            }
        }
        let bogus = || Some(vec![0xff; 8]);
        let charset = || Some(vec![0, 7, 9]);
        let no_stream = || None;
        let no_charset = || None;
        let (type0, type2) = (true, false);
        assert_eq!(kind(cid_to_gid_for(type0, bogus, charset)), "charset");
        assert_eq!(kind(cid_to_gid_for(type0, bogus, no_charset)), "identity");
        assert_eq!(kind(cid_to_gid_for(type2, bogus, charset)), "stream");
        assert_eq!(kind(cid_to_gid_for(type2, no_stream, charset)), "identity");
    }

    // Rule `no-go-int-wrap-pdf`: a CID list at the end of the integer range
    // does not wrap to negative CIDs.
    #[test]
    fn cid_widths_do_not_wrap() {
        let widths = Object::Array(std::sync::Arc::new(vec![
            Object::Integer(1000),
            Object::Integer(500),
        ]));
        let w = [Object::Integer(i64::MAX), widths];
        let out = parse_cid_widths(&Document::empty(), &w);
        assert_eq!(out.len(), 1);
        assert_eq!(out[&i64::MAX], 1.0);
    }
}
