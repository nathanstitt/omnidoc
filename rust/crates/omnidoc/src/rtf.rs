//! The RTF converter (Go `pkg/internal/rtf`) and the RTF frontend (Go
//! `rtf_frontend.go`): RTF to the HTML of the reflow pipeline. The
//! converter reads paragraphs and character formats, alignment and
//! indents, the font, colour and style tables, hyperlink fields, lists,
//! tables, PNG and JPEG pictures, the page geometry, and the cp1252 and
//! `\u` escapes. An unknown control word is skipped and an unknown `{\*…}`
//! destination is ignored, as the RTF specification says.
//!
//! Text is bytes: the bytes of a document go to the HTML as they are (a
//! document in UTF-8 reads correctly; `\ansicpg` is not read).
//!
//! Go defects that the port does not copy (each has a rule in
//! `tests/rtf.rs`): a parameter saturates (Go wraps); `\u` out of the
//! range of a character is U+FFFD (Go truncates to 32 bits); `\binN` data
//! is skipped (Go reads it as RTF); the `\u` alternative characters are
//! skipped in each destination (Go: only in the body); a font name is
//! escaped in the `style` attribute; `HYPERLINK \l` (a bookmark) is plain
//! text (Go links to the bookmark name); `HYPERLINK` is found without
//! `ToUpper` offsets (which can panic in Go); text in a picture group after
//! its picture is ignored (a nil dereference in Go).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::frontends::base64;

/// Go `ErrNotRTF`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotRtf;

impl std::fmt::Display for NotRtf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("rtf: not an RTF document")
    }
}

impl std::error::Error for NotRtf {}

/// The cap on `\ilvl`: the HTML opens one list for each level, so an
/// unbounded level is an unbounded output. Word has nine levels.
const MAX_LIST_LEVEL: i64 = 64;

// ---------------------------------------------------------------- tokens

#[derive(Debug, Clone, Copy, PartialEq)]
enum Tok<'a> {
    Eof,
    Open,
    Close,
    /// A control word or symbol, with its parameter.
    Control {
        word: &'a [u8],
        param: Option<i64>,
    },
    /// Text (with `\\`, `\{` and `\}` as text).
    Text(&'a [u8]),
    /// A `\'hh` byte.
    Hex(u8),
    /// The data of `\binN`.
    Bin(&'a [u8]),
}

struct Tokenizer<'a> {
    src: &'a [u8],
    pos: usize,
}

fn hex_val(c: u8) -> Option<u8> {
    (c as char).to_digit(16).map(|d| d as u8)
}

impl<'a> Tokenizer<'a> {
    /// The next token. Bad input does not fail: a stray byte is text and a
    /// cut escape at the end is dropped.
    fn next(&mut self) -> Tok<'a> {
        loop {
            let Some(&ch) = self.src.get(self.pos) else {
                return Tok::Eof;
            };
            match ch {
                b'{' => {
                    self.pos += 1;
                    return Tok::Open;
                }
                b'}' => {
                    self.pos += 1;
                    return Tok::Close;
                }
                // Line ends are not text in RTF (writers wrap lines).
                b'\r' | b'\n' => self.pos += 1,
                b'\\' => {
                    if let Some(t) = self.control() {
                        return t;
                    }
                }
                _ => return self.text(),
            }
        }
    }

    /// The token after a backslash; `None` for a bad `\'` escape, which is
    /// dropped.
    fn control(&mut self) -> Option<Tok<'a>> {
        self.pos += 1;
        let Some(&ch) = self.src.get(self.pos) else {
            return Some(Tok::Eof);
        };
        if !ch.is_ascii_alphabetic() {
            self.pos += 1;
            return match ch {
                b'\\' | b'{' | b'}' => Some(Tok::Text(&self.src[self.pos - 1..self.pos])),
                b'\'' => {
                    let hi = self.src.get(self.pos).copied().and_then(hex_val);
                    let lo = self.src.get(self.pos + 1).copied().and_then(hex_val);
                    let (Some(hi), Some(lo)) = (hi, lo) else {
                        return None;
                    };
                    self.pos += 2;
                    Some(Tok::Hex(hi << 4 | lo))
                }
                // `\` and a line end is `\par`.
                b'\r' | b'\n' => Some(Tok::Control {
                    word: b"par",
                    param: None,
                }),
                _ => Some(Tok::Control {
                    word: &self.src[self.pos - 1..self.pos],
                    param: None,
                }),
            };
        }
        let start = self.pos;
        while self.src.get(self.pos).is_some_and(u8::is_ascii_alphabetic) {
            self.pos += 1;
        }
        let word = &self.src[start..self.pos];
        let mut param = None;
        if let Some(&c) = self.src.get(self.pos) {
            if c == b'-' || c.is_ascii_digit() {
                let neg = c == b'-';
                if neg {
                    self.pos += 1;
                }
                let mut n: i64 = 0;
                while let Some(d) = self.src.get(self.pos).filter(|d| d.is_ascii_digit()) {
                    n = n.saturating_mul(10).saturating_add(i64::from(d - b'0'));
                    self.pos += 1;
                }
                param = Some(if neg { -n } else { n });
            }
        }
        // One space after a control word is part of it.
        if self.src.get(self.pos) == Some(&b' ') {
            self.pos += 1;
        }
        if word == b"bin" {
            if let Some(n) = param.filter(|&n| n > 0) {
                let end = self.pos.saturating_add(n as usize).min(self.src.len());
                let data = &self.src[self.pos..end];
                self.pos = end;
                return Some(Tok::Bin(data));
            }
        }
        Some(Tok::Control { word, param })
    }

    fn text(&mut self) -> Tok<'a> {
        let start = self.pos;
        while let Some(&c) = self.src.get(self.pos) {
            if matches!(c, b'{' | b'}' | b'\\' | b'\r' | b'\n') {
                break;
            }
            self.pos += 1;
        }
        Tok::Text(&self.src[start..self.pos])
    }
}

/// The Windows-1252 characters of 0x80 to 0x9F; the other bytes are the
/// Latin-1 code points.
const CP1252_HIGH: [u16; 32] = [
    0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0x008D, 0x017D, 0x008F, 0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x009D, 0x017E, 0x0178,
];

fn cp1252(b: u8) -> char {
    let cp = if (0x80..=0x9F).contains(&b) {
        u32::from(CP1252_HIGH[usize::from(b - 0x80)])
    } else {
        u32::from(b)
    };
    char::from_u32(cp).expect("a cp1252 character")
}

// ---------------------------------------------------------- byte strings

/// The characters of bytes as Go `range` decodes them: each byte that is
/// not UTF-8 is one U+FFFD.
fn go_chars(s: &[u8]) -> Vec<char> {
    let mut out = Vec::new();
    for chunk in s.utf8_chunks() {
        out.extend(chunk.valid().chars());
        out.extend(chunk.invalid().iter().map(|_| char::REPLACEMENT_CHARACTER));
    }
    out
}

fn char_bytes(c: char) -> Vec<u8> {
    c.to_string().into_bytes()
}

/// Go `strings.TrimSpace` on bytes: Unicode white space at each end; a byte
/// that is not UTF-8 is not white space.
fn trim_space(s: &[u8]) -> &[u8] {
    let mut start = 0;
    while start < s.len() {
        match leading_char(&s[start..]) {
            Some((c, n)) if c.is_whitespace() => start += n,
            _ => break,
        }
    }
    let mut end = s.len();
    while end > start {
        match trailing_char(&s[start..end]) {
            Some((c, n)) if c.is_whitespace() => end -= n,
            _ => break,
        }
    }
    &s[start..end]
}

fn leading_char(s: &[u8]) -> Option<(char, usize)> {
    let n = s.utf8_chunks().next()?.valid().chars().next()?;
    Some((n, n.len_utf8()))
}

fn trailing_char(s: &[u8]) -> Option<(char, usize)> {
    (1..=4.min(s.len())).find_map(|n| {
        let c = std::str::from_utf8(&s[s.len() - n..])
            .ok()?
            .chars()
            .next()?;
        (c.len_utf8() == n).then_some((c, n))
    })
}

/// Go `strings.Fields` joined by one space (for matching names).
fn fields_joined(s: &[u8]) -> String {
    String::from_utf8_lossy(s)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Go `html.EscapeString`.
fn escape_html(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for &b in s {
        match b {
            b'&' => out.extend_from_slice(b"&amp;"),
            b'\'' => out.extend_from_slice(b"&#39;"),
            b'<' => out.extend_from_slice(b"&lt;"),
            b'>' => out.extend_from_slice(b"&gt;"),
            b'"' => out.extend_from_slice(b"&#34;"),
            _ => out.push(b),
        }
    }
    out
}

/// Go `strings.Map` that drops spaces and tabs: a byte that is not UTF-8
/// becomes U+FFFD.
fn drop_space(s: &[u8]) -> Vec<u8> {
    if s.is_ascii() || std::str::from_utf8(s).is_ok() {
        return s
            .iter()
            .copied()
            .filter(|&b| b != b' ' && b != b'\t')
            .collect();
    }
    let mut out = Vec::with_capacity(s.len());
    for c in go_chars(s) {
        if c != ' ' && c != '\t' {
            out.extend_from_slice(&char_bytes(c));
        }
    }
    out
}

/// Go `hex.DecodeString`: the bytes, or the Go error text.
fn hex_decode(s: &[u8]) -> Result<Vec<u8>, String> {
    let bad = |b: u8| {
        let c = char::from(b);
        let printable = matches!(b, 0x20..=0x7E | 0xA1..=0xAC | 0xAE..=0xFF);
        if printable {
            format!("encoding/hex: invalid byte: U+{:04X} '{c}'", b)
        } else {
            format!("encoding/hex: invalid byte: U+{:04X}", b)
        }
    };
    let mut out = Vec::with_capacity(s.len() / 2);
    for pair in s.chunks(2) {
        let hi = hex_val(pair[0]).ok_or_else(|| bad(pair[0]))?;
        let Some(&q) = pair.get(1) else {
            return Err("encoding/hex: odd length hex string".into());
        };
        let lo = hex_val(q).ok_or_else(|| bad(q))?;
        out.push(hi << 4 | lo);
    }
    Ok(out)
}

/// Go `trimPt`.
fn pt(v: f64) -> String {
    omnidoc_gostd::format_f(v)
}

fn twips_pt(tw: i64) -> String {
    pt(tw as f64 / 20.0)
}

// ------------------------------------------------------------- converter

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Dest {
    #[default]
    None,
    Skip,
    FontTbl,
    ColorTbl,
    FldInst,
    Pict,
    StyleSheet,
    PnText,
}

/// The character format that the groups scope.
#[derive(Debug, Clone, PartialEq)]
struct CharState {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    size_pt: f64,
    color_idx: i64,
    highlight_idx: i64,
    font_idx: i64,
    href: Vec<u8>,
}

impl CharState {
    fn plain(href: Vec<u8>) -> Self {
        CharState {
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            size_pt: 0.0,
            color_idx: -1,
            highlight_idx: -1,
            font_idx: -1,
            href,
        }
    }
}

/// The paragraph format (`\pard` resets it).
#[derive(Debug, Clone, Default)]
struct ParaState {
    align: &'static str,
    left_tw: i64,
    first_tw: i64,
    space_before_tw: i64,
    after_tw: i64,
    in_table: bool,
    /// The `\s` style; its stylesheet name gives the block (a heading, a
    /// quote, a code block, a rule).
    style_num: i64,
    /// `\outlinelevelN` + 1 (0 when not set): a heading without a style.
    outline: i64,
    list_id: i64,
    list_level: i64,
}

/// The instruction of a `{\field …}`, shared by its groups.
type Field = Rc<RefCell<Vec<u8>>>;

#[derive(Debug, Clone)]
struct GroupState {
    char: CharState,
    para: ParaState,
    dest: Dest,
    uc_skip: i64,
    field: Option<Field>,
}

struct Run {
    state: CharState,
    text: Vec<u8>,
}

#[derive(Default)]
struct Pict {
    /// "png" or "jpeg"; "" is a format that is not read.
    kind: &'static str,
    hex: Vec<u8>,
    w_goal: i64,
    h_goal: i64,
}

struct ListItem {
    level: i64,
    id: i64,
    ordered: bool,
    html: Vec<u8>,
}

struct Converter<'a, 'l> {
    tz: Tokenizer<'a>,
    stack: Vec<GroupState>,
    fonts: HashMap<i64, Vec<u8>>,
    font_name: Vec<u8>,
    font_cur: i64,
    colors: Vec<String>,
    color_cur: Option<(i64, i64, i64)>,
    styles: HashMap<i64, Vec<u8>>,
    style_name: Vec<u8>,
    style_cur: i64,
    /// The stylesheet entry is not a paragraph style (`\cs`, `\ds`, `\ts`).
    style_skip: bool,
    log: &'l mut dyn FnMut(String),
    blocks: Vec<Vec<u8>>,
    runs: Vec<Run>,
    pn_marker: Vec<u8>,
    list_items: Vec<ListItem>,
    cell_blocks: Vec<Vec<u8>>,
    row_cells: Vec<Vec<u8>>,
    table_rows: Vec<Vec<Vec<u8>>>,
    header_rows: Vec<bool>,
    row_header: bool,
    pict: Option<Pict>,
    /// The `\u` alternative characters still to skip.
    pending_skip: i64,
    /// A `\*` waits for its destination word.
    pending_star: bool,
    paper_w: i64,
    paper_h: i64,
    marg_l: i64,
    marg_r: i64,
    marg_t: i64,
    marg_b: i64,
}

/// Go `ToHTML`: an RTF document as a standalone HTML document. `log` takes
/// the messages of the parts that are left out (a picture format, bad
/// picture data).
pub fn to_html(data: &[u8], log: &mut dyn FnMut(String)) -> Result<Vec<u8>, NotRtf> {
    let head = String::from_utf8_lossy(&data[..data.len().min(16)]);
    if !head
        .trim_start_matches(['\u{FEFF}', ' ', '\t', '\r', '\n'])
        .starts_with("{\\rtf")
    {
        return Err(NotRtf);
    }
    let mut c = Converter {
        tz: Tokenizer { src: data, pos: 0 },
        stack: vec![GroupState {
            char: CharState::plain(Vec::new()),
            para: ParaState::default(),
            dest: Dest::None,
            uc_skip: 1,
            field: None,
        }],
        fonts: HashMap::new(),
        font_name: Vec::new(),
        font_cur: 0,
        colors: Vec::new(),
        color_cur: None,
        styles: HashMap::new(),
        style_name: Vec::new(),
        style_cur: 0,
        style_skip: false,
        log,
        blocks: Vec::new(),
        runs: Vec::new(),
        pn_marker: Vec::new(),
        list_items: Vec::new(),
        cell_blocks: Vec::new(),
        row_cells: Vec::new(),
        table_rows: Vec::new(),
        header_rows: Vec::new(),
        row_header: false,
        pict: None,
        pending_skip: 0,
        pending_star: false,
        paper_w: 0,
        paper_h: 0,
        marg_l: 0,
        marg_r: 0,
        marg_t: 0,
        marg_b: 0,
    };
    c.convert();
    Ok(c.document())
}

impl Converter<'_, '_> {
    fn top(&self) -> &GroupState {
        self.stack.last().expect("the root group")
    }

    fn top_mut(&mut self) -> &mut GroupState {
        self.stack.last_mut().expect("the root group")
    }

    fn convert(&mut self) {
        loop {
            match self.tz.next() {
                Tok::Eof => {
                    self.flush_paragraph();
                    self.flush_list();
                    self.flush_table();
                    return;
                }
                Tok::Open => {
                    let cur = self.top().clone();
                    self.stack.push(cur);
                    self.pending_star = false;
                }
                Tok::Close => {
                    if self.stack.len() > 1 {
                        let closing = self.stack.pop().expect("a group");
                        self.close_destination(closing.dest);
                    }
                    self.pending_star = false;
                }
                Tok::Control { word, param } => self.control(word, param),
                Tok::Text(s) => self.text(s),
                Tok::Hex(b) => {
                    if !self.swallow_fallback() {
                        self.text(&char_bytes(cp1252(b)));
                    }
                }
                Tok::Bin(data) => {
                    if self.top().dest == Dest::Pict {
                        if let Some(p) = &mut self.pict {
                            for b in data {
                                p.hex.extend_from_slice(format!("{b:02x}").as_bytes());
                            }
                        }
                    }
                }
            }
        }
    }

    fn close_destination(&mut self, dest: Dest) {
        match dest {
            Dest::FontTbl => self.flush_font_name(),
            Dest::StyleSheet => self.flush_style_name(),
            Dest::Pict if self.pict.is_some() && self.top().dest != Dest::Pict => self.flush_pict(),
            _ => {}
        }
    }

    fn swallow_fallback(&mut self) -> bool {
        if self.pending_skip > 0 {
            self.pending_skip -= 1;
            return true;
        }
        false
    }

    fn control(&mut self, word: &[u8], param: Option<i64>) {
        let dest = self.top().dest;
        // In a skipped destination only the groups count.
        if dest == Dest::Skip {
            return;
        }
        if self.pending_star {
            self.pending_star = false;
            // `\*\fldinst` is the one ignorable destination that is read.
            self.top_mut().dest = if word == b"fldinst" {
                Dest::FldInst
            } else {
                Dest::Skip
            };
            return;
        }
        let p = param.unwrap_or(0);
        let on = param.is_none_or(|n| n != 0);
        let t = self.stack.last_mut().expect("the root group");
        match word {
            b"*" => self.pending_star = true,
            b"uc" => t.uc_skip = p,
            b"u" => {
                if self.swallow_fallback() {
                    // A `\u` in the alternative of another `\u`.
                    return;
                }
                let cp = if p < 0 { p + 65536 } else { p };
                let c = u32::try_from(cp)
                    .ok()
                    .and_then(char::from_u32)
                    .unwrap_or(char::REPLACEMENT_CHARACTER);
                let uc = self.top().uc_skip;
                self.text(&char_bytes(c));
                self.pending_skip = uc;
            }
            b"fonttbl" => t.dest = Dest::FontTbl,
            // An entry ends at each `;`; the first `;` is the "auto" entry 0.
            b"colortbl" => t.dest = Dest::ColorTbl,
            b"pict" => {
                t.dest = Dest::Pict;
                self.pict = Some(Pict::default());
            }
            b"field" => t.field = Some(Rc::new(RefCell::new(Vec::new()))),
            b"fldrslt" => {
                let url = t.field.as_ref().and_then(|f| hyperlink_url(&f.borrow()));
                if let Some(url) = url {
                    t.char.href = url;
                }
            }
            b"info"
            | b"header"
            | b"footer"
            | b"headerl"
            | b"headerr"
            | b"headerf"
            | b"footerl"
            | b"footerr"
            | b"footerf"
            | b"ftnsep"
            | b"ftnsepc"
            | b"aftnsep"
            | b"aftnsepc"
            | b"listtable"
            | b"listoverridetable"
            | b"revtbl"
            | b"generator"
            | b"themedata"
            | b"colorschememapping"
            | b"latentstyles"
            | b"datastore"
            | b"rsidtbl"
            | b"xmlnstbl"
            | b"filetbl"
            | b"objdata" => t.dest = Dest::Skip,
            b"stylesheet" => {
                t.dest = Dest::StyleSheet;
                self.style_skip = false;
            }
            // The list marker is kept: it tells a bullet from a number.
            b"pntext" | b"listtext" => {
                t.dest = Dest::PnText;
                self.pn_marker.clear();
            }
            b"f" if dest == Dest::FontTbl => {
                self.flush_font_name();
                self.font_cur = p;
            }
            b"f" => t.char.font_idx = p,
            b"s" if dest == Dest::StyleSheet => {
                self.flush_style_name();
                self.style_cur = p;
                self.style_skip = false;
            }
            b"s" => t.para.style_num = p,
            b"cs" | b"ds" | b"ts" | b"tsrowd" if dest == Dest::StyleSheet => {
                self.flush_style_name();
                self.style_skip = true;
            }
            b"red" | b"green" | b"blue" => {
                let v = p.clamp(0, 255);
                let (r, g, b) = self.color_cur.get_or_insert((0, 0, 0));
                match word {
                    b"red" => *r = v,
                    b"green" => *g = v,
                    _ => *b = v,
                }
            }
            b"pngblip" | b"jpegblip" | b"picwgoal" | b"pichgoal" => {
                if let Some(pict) = &mut self.pict {
                    match word {
                        b"pngblip" => pict.kind = "png",
                        b"jpegblip" => pict.kind = "jpeg",
                        b"picwgoal" => pict.w_goal = p,
                        _ => pict.h_goal = p,
                    }
                }
            }
            b"par" => self.flush_paragraph(),
            b"pard" => t.para = ParaState::default(),
            b"line" => self.append_raw(b"<br>"),
            b"tab" => self.append_text(b"\t"),
            b"ql" => t.para.align = "",
            b"qc" => t.para.align = "center",
            b"qr" => t.para.align = "right",
            b"qj" => t.para.align = "justify",
            b"li" => t.para.left_tw = p,
            b"fi" => t.para.first_tw = p,
            b"sb" => t.para.space_before_tw = p,
            b"sa" => t.para.after_tw = p,
            b"outlinelevel" => t.para.outline = p.saturating_add(1),
            b"ls" => t.para.list_id = p,
            b"ilvl" => t.para.list_level = p.clamp(0, MAX_LIST_LEVEL),
            b"plain" => t.char = CharState::plain(std::mem::take(&mut t.char.href)),
            b"b" => t.char.bold = on,
            b"i" => t.char.italic = on,
            b"ul" => t.char.underline = on,
            b"ulnone" => t.char.underline = false,
            b"strike" => t.char.strike = on,
            b"fs" => t.char.size_pt = p as f64 / 2.0,
            b"cf" => t.char.color_idx = p,
            b"highlight" | b"cb" | b"chcbpat" => t.char.highlight_idx = p,
            b"intbl" => t.para.in_table = true,
            b"trowd" => self.row_header = false,
            b"trhdr" => self.row_header = true,
            b"cell" => self.end_cell(),
            b"row" => self.end_row(),
            b"paperw" => self.paper_w = p,
            b"paperh" => self.paper_h = p,
            b"margl" => self.marg_l = p,
            b"margr" => self.marg_r = p,
            b"margt" => self.marg_t = p,
            b"margb" => self.marg_b = p,
            b"~" => self.append_text("\u{a0}".as_bytes()),
            b"_" => self.append_text("\u{2011}".as_bytes()),
            b"bullet" => self.append_text("•".as_bytes()),
            b"endash" => self.append_text("–".as_bytes()),
            b"emdash" => self.append_text("—".as_bytes()),
            b"lquote" => self.append_text("‘".as_bytes()),
            b"rquote" => self.append_text("’".as_bytes()),
            b"ldblquote" => self.append_text("“".as_bytes()),
            b"rdblquote" => self.append_text("”".as_bytes()),
            // An unknown control word is skipped (and `\-`, an optional
            // hyphen, is nothing).
            _ => {}
        }
    }

    /// Text, by destination.
    fn text(&mut self, s: &[u8]) {
        let dest = self.top().dest;
        if dest == Dest::Skip {
            return;
        }
        let swallowed;
        let mut s = s;
        if self.pending_skip > 0 {
            // The alternative characters of a `\u`.
            let chars = go_chars(s);
            let n = chars
                .len()
                .min(usize::try_from(self.pending_skip).unwrap_or(usize::MAX));
            self.pending_skip -= n as i64;
            swallowed = chars[n..].iter().collect::<String>().into_bytes();
            if swallowed.is_empty() {
                return;
            }
            s = &swallowed;
        }
        match dest {
            Dest::Skip => {}
            Dest::FontTbl => self.font_name.extend_from_slice(s),
            Dest::StyleSheet => {
                let parts: Vec<&[u8]> = s.split(|&b| b == b';').collect();
                for (i, part) in parts.iter().enumerate() {
                    self.style_name.extend_from_slice(part);
                    if i + 1 < parts.len() {
                        self.flush_style_name();
                    }
                }
            }
            Dest::PnText => self.pn_marker.extend_from_slice(s),
            Dest::ColorTbl => {
                for _ in s.iter().filter(|&&b| b == b';') {
                    self.flush_color_entry();
                }
            }
            Dest::FldInst => {
                if let Some(f) = &self.top().field {
                    f.borrow_mut().extend_from_slice(s);
                }
            }
            Dest::Pict => {
                if let Some(p) = &mut self.pict {
                    p.hex.extend_from_slice(&drop_space(s));
                }
            }
            Dest::None => self.append_text(s),
        }
    }

    fn flush_style_name(&mut self) {
        let name = trim_space(&self.style_name);
        let name = trim_space(name.strip_suffix(b";").unwrap_or(name)).to_vec();
        self.style_name.clear();
        if !name.is_empty() && !self.style_skip {
            self.styles.insert(self.style_cur, name);
        }
    }

    fn flush_font_name(&mut self) {
        let name = trim_space(&self.font_name);
        let name = name.strip_suffix(b";").unwrap_or(name).to_vec();
        if !name.is_empty() {
            self.fonts.insert(self.font_cur, name);
        }
        self.font_name.clear();
    }

    /// One colour entry, at its `;` (an entry with no colour is "auto").
    fn flush_color_entry(&mut self) {
        let entry = self
            .color_cur
            .take()
            .map_or_else(String::new, |(r, g, b)| format!("{r:02X}{g:02X}{b:02X}"));
        self.colors.push(entry);
    }

    /// Text in the current run, or in the list marker in a `\pntext`.
    fn append_text(&mut self, s: &[u8]) {
        if self.top().dest == Dest::PnText {
            self.pn_marker.extend_from_slice(s);
            return;
        }
        self.append_raw(&escape_html(s));
    }

    /// HTML in the current run; a change of format starts a run.
    fn append_raw(&mut self, s: &[u8]) {
        if self.top().dest == Dest::PnText {
            return;
        }
        let st = &self.top().char;
        if self.runs.last().is_none_or(|r| r.state != *st) {
            let state = st.clone();
            self.runs.push(Run {
                state,
                text: Vec::new(),
            });
        }
        self.runs
            .last_mut()
            .expect("a run")
            .text
            .extend_from_slice(s);
    }

    /// Go `flushParagraph`: the paragraph as a block, a table cell, or a
    /// list item. The stylesheet name gives the block: "heading N" (or
    /// `\outlinelevel`), Quote, CodeBlock and HorizontalRule.
    fn flush_paragraph(&mut self) {
        let para = self.top().para.clone();
        let inner = self.render_runs();
        self.runs.clear();
        let marker = trim_space(&self.pn_marker).to_vec();
        self.pn_marker.clear();

        if !para.in_table && (para.list_id > 0 || !marker.is_empty()) {
            self.flush_table();
            self.list_items.push(ListItem {
                level: para.list_level,
                id: para.list_id,
                ordered: marker_is_ordered(&marker),
                html: inner,
            });
            return;
        }

        let style = omnidoc_gostd::to_lower(&fields_joined(
            self.styles
                .get(&para.style_num)
                .map_or(&[][..], Vec::as_slice),
        ));
        let attr = para_style_attr(&para);
        let block = match style.as_str() {
            "horizontalrule" | "horizontal rule" => b"<hr>".to_vec(),
            "codeblock" | "html preformatted" => {
                let inner = String::from_utf8_lossy(&inner).replace("<br>", "\n");
                [b"<pre>", inner.as_bytes(), b"</pre>"].concat()
            }
            "quote" | "blockquote" | "block quote" | "intense quote" => [
                b"<blockquote><p".as_slice(),
                attr.as_bytes(),
                b">",
                &inner,
                b"</p></blockquote>",
            ]
            .concat(),
            _ => {
                let tag = match heading_of(&style, para.outline) {
                    0 => "p".to_string(),
                    n => format!("h{n}"),
                };
                [
                    format!("<{tag}{attr}>").as_bytes(),
                    &inner,
                    format!("</{tag}>").as_bytes(),
                ]
                .concat()
            }
        };
        if para.in_table {
            self.cell_blocks.push(block);
            return;
        }
        self.flush_table();
        self.flush_list();
        self.blocks.push(block);
    }

    /// Go `flushList`: the list items as nested lists. A deeper item opens
    /// a list in the open item; a top-level item of another `\ls` starts a
    /// new list.
    fn flush_list(&mut self) {
        if self.list_items.is_empty() {
            return;
        }
        let mut sb = Vec::new();
        let mut stack: Vec<&str> = Vec::new();
        let mut open_li = false;
        let close_one = |sb: &mut Vec<u8>, stack: &mut Vec<&str>, open_li: &mut bool| {
            if *open_li {
                sb.extend_from_slice(b"</li>");
            }
            let tag = stack.pop().expect("an open list");
            sb.extend_from_slice(format!("</{tag}>").as_bytes());
            *open_li = !stack.is_empty();
        };
        let mut last_top_id = -1;
        for it in &self.list_items {
            let depth = it.level as usize + 1;
            if it.level == 0 {
                if !stack.is_empty() && it.id != last_top_id {
                    while !stack.is_empty() {
                        close_one(&mut sb, &mut stack, &mut open_li);
                    }
                }
                last_top_id = it.id;
            }
            while stack.len() > depth {
                close_one(&mut sb, &mut stack, &mut open_li);
            }
            if stack.len() == depth && open_li {
                sb.extend_from_slice(b"</li>");
            }
            while stack.len() < depth {
                let tag = if it.ordered { "ol" } else { "ul" };
                sb.extend_from_slice(format!("<{tag}>").as_bytes());
                stack.push(tag);
            }
            sb.extend_from_slice(b"<li>");
            sb.extend_from_slice(&it.html);
            open_li = true;
        }
        while !stack.is_empty() {
            close_one(&mut sb, &mut stack, &mut open_li);
        }
        self.list_items.clear();
        self.blocks.push(sb);
    }

    fn render_runs(&self) -> Vec<u8> {
        let mut sb = Vec::new();
        for r in self.runs.iter().filter(|r| !r.text.is_empty()) {
            let (open, close) = self.run_wrappers(&r.state);
            sb.extend_from_slice(open.as_bytes());
            sb.extend_from_slice(&r.text);
            sb.extend_from_slice(close.as_bytes());
        }
        sb
    }

    /// The tags around a run. A monospace font is inline code (what the
    /// writer of the project gives for code); another font is a
    /// `font-family`.
    fn run_wrappers(&self, st: &CharState) -> (String, String) {
        let mut styles = Vec::new();
        let mut code = false;
        if st.size_pt > 0.0 {
            styles.push(format!("font-size:{}pt", pt(st.size_pt)));
        }
        if st.font_idx >= 0 {
            if let Some(name) = self.fonts.get(&st.font_idx) {
                if is_mono_family(name) {
                    code = true;
                } else {
                    styles.push(format!("font-family:{}", quote_font_family(name)));
                }
            }
        }
        if let Some(rgb) = self.color_at(st.color_idx) {
            styles.push(format!("color:#{rgb}"));
        }
        if let Some(rgb) = self.color_at(st.highlight_idx) {
            styles.push(format!("background-color:#{rgb}"));
        }
        let mut open = String::new();
        let mut close = String::new();
        if !st.href.is_empty() {
            open.push_str("<a href=\"");
            open.push_str(&String::from_utf8_lossy(&escape_html(&st.href)));
            open.push_str("\">");
        }
        if !styles.is_empty() {
            open.push_str(&format!("<span style=\"{}\">", styles.join(";")));
        }
        let tags = [
            (code, "code"),
            (st.bold, "b"),
            (st.italic, "i"),
            (st.underline, "u"),
            (st.strike, "s"),
        ];
        for (on, tag) in tags {
            if on {
                open.push_str(&format!("<{tag}>"));
            }
        }
        for (on, tag) in tags.iter().rev() {
            if *on {
                close.push_str(&format!("</{tag}>"));
            }
        }
        if !styles.is_empty() {
            close.push_str("</span>");
        }
        if !st.href.is_empty() {
            close.push_str("</a>");
        }
        (open, close)
    }

    /// A colour of the table; `None` for "auto", 0, and an index out of
    /// the table.
    fn color_at(&self, idx: i64) -> Option<&str> {
        usize::try_from(idx)
            .ok()
            .filter(|&i| i > 0)
            .and_then(|i| self.colors.get(i))
            .map(String::as_str)
            .filter(|c| !c.is_empty())
    }

    /// The runs are the last (often the only) paragraph of the cell.
    fn end_cell(&mut self) {
        let attr = para_style_attr(&self.top().para);
        let inner = self.render_runs();
        if !inner.is_empty() || self.cell_blocks.is_empty() {
            self.cell_blocks
                .push([format!("<p{attr}>").as_bytes(), &inner, b"</p>"].concat());
        }
        self.runs.clear();
        let cell = std::mem::take(&mut self.cell_blocks).concat();
        self.row_cells.push(cell);
    }

    fn end_row(&mut self) {
        if self.row_cells.is_empty() {
            return;
        }
        self.table_rows.push(std::mem::take(&mut self.row_cells));
        self.header_rows.push(self.row_header);
        self.row_header = false;
    }

    /// The table rows (`\trhdr` rows as header cells).
    fn flush_table(&mut self) {
        if self.table_rows.is_empty() {
            return;
        }
        self.flush_list();
        let mut sb = b"<table style=\"border-collapse:collapse\">".to_vec();
        for (i, row) in self.table_rows.iter().enumerate() {
            let tag = if self.header_rows.get(i) == Some(&true) {
                "th"
            } else {
                "td"
            };
            sb.extend_from_slice(b"<tr>");
            for cell in row {
                sb.extend_from_slice(
                    format!("<{tag} style=\"border:1px solid #808080;padding:2pt 4pt\">")
                        .as_bytes(),
                );
                sb.extend_from_slice(cell);
                sb.extend_from_slice(format!("</{tag}>").as_bytes());
            }
            sb.extend_from_slice(b"</tr>");
        }
        sb.extend_from_slice(b"</table>");
        self.blocks.push(sb);
        self.table_rows.clear();
        self.header_rows.clear();
    }

    /// The picture as a data URI image.
    fn flush_pict(&mut self) {
        let Some(p) = self.pict.take() else {
            return;
        };
        if p.kind.is_empty() {
            (self.log)(
                "rtf: skipping picture in an unsupported format (only png/jpeg embed)".into(),
            );
            return;
        }
        let raw = match hex_decode(&p.hex) {
            Ok(raw) if !raw.is_empty() => raw,
            other => {
                let err = other.err().unwrap_or_else(|| "<nil>".into());
                (self.log)(format!("rtf: skipping malformed picture data: {err}"));
                return;
            }
        };
        let mime = if p.kind == "jpeg" {
            "image/jpeg"
        } else {
            "image/png"
        };
        let mut attrs = String::new();
        // 15 twips are one pixel at 96 dpi.
        if p.w_goal > 0 {
            attrs.push_str(&format!(" width=\"{}\"", p.w_goal / 15));
        }
        if p.h_goal > 0 {
            attrs.push_str(&format!(" height=\"{}\"", p.h_goal / 15));
        }
        let img = format!("<img src=\"data:{mime};base64,{}\"{attrs}>", base64(&raw));
        self.append_raw(img.as_bytes());
    }

    fn document(&self) -> Vec<u8> {
        let mut sb =
            String::from("<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<style>\n");
        sb.push_str("body { font-family: 'Times New Roman', serif; font-size: 12pt; }\n");
        if self.paper_w > 0 && self.paper_h > 0 {
            // RTF's margins when a document gives none.
            let or = |tw: i64, def: i64| twips_pt(if tw == 0 { def } else { tw });
            sb.push_str(&format!(
                "@page {{ size: {}pt {}pt; margin: {}pt {}pt {}pt {}pt }}\n",
                twips_pt(self.paper_w),
                twips_pt(self.paper_h),
                or(self.marg_t, 1440),
                or(self.marg_r, 1800),
                or(self.marg_b, 1440),
                or(self.marg_l, 1800)
            ));
        }
        sb.push_str("</style>\n</head>\n<body>\n");
        let mut out = sb.into_bytes();
        for b in &self.blocks {
            out.extend_from_slice(b);
            out.push(b'\n');
        }
        out.extend_from_slice(b"</body>\n</html>\n");
        out
    }
}

/// The target of a `HYPERLINK` field instruction. A bookmark (`\l`) is
/// not a link: the bookmarks of the document are not kept.
fn hyperlink_url(inst: &[u8]) -> Option<Vec<u8>> {
    const KEY: &[u8] = b"HYPERLINK";
    let s = trim_space(inst);
    let i = s
        .windows(KEY.len())
        .position(|w| w.eq_ignore_ascii_case(KEY))?;
    let s = trim_space(&s[i + KEY.len()..]);
    if s == b"\\l" || s.starts_with(b"\\l ") {
        return None;
    }
    if let Some(rest) = s.strip_prefix(b"\"") {
        if let Some(end) = rest.iter().position(|&b| b == b'"') {
            return Some(rest[..end].to_vec());
        }
    }
    // The first field (`s` has no white space at its start).
    let end = (0..s.len())
        .find(|&k| leading_char(&s[k..]).is_some_and(|(c, _)| c.is_whitespace()))
        .unwrap_or(s.len());
    (end > 0).then(|| s[..end].to_vec())
}

/// Go `headingOf`: a "heading N" style, then `\outlinelevel`; 0 is not a
/// heading.
fn heading_of(style: &str, outline: i64) -> i64 {
    if let Some(lvl) = style
        .strip_prefix("heading ")
        .and_then(omnidoc_gostd::atoi)
        .filter(|&l| l >= 1)
    {
        return lvl.min(6);
    }
    if outline >= 1 {
        return outline.min(6);
    }
    0
}

/// A `\pntext` marker of a numbered item ("1.", "iv)", "a.") and not a
/// bullet.
fn marker_is_ordered(m: &[u8]) -> bool {
    match m.first() {
        None => false,
        Some(c) if c.is_ascii_digit() => true,
        Some(c) => {
            m.len() >= 2 && (m.ends_with(b".") || m.ends_with(b")")) && c.is_ascii_alphabetic()
        }
    }
}

/// A family name as a CSS string in an HTML attribute.
fn quote_font_family(name: &[u8]) -> String {
    let name: Vec<u8> = name.iter().copied().filter(|&b| b != b'\'').collect();
    format!("'{}'", String::from_utf8_lossy(&escape_html(&name)))
}

fn is_mono_family(name: &[u8]) -> bool {
    let l = omnidoc_gostd::to_lower(&String::from_utf8_lossy(name));
    ["courier", "consolas", "menlo", "monaco", "mono"]
        .iter()
        .any(|m| l.contains(m))
}

fn para_style_attr(p: &ParaState) -> String {
    let mut styles = Vec::new();
    if !p.align.is_empty() {
        styles.push(format!("text-align:{}", p.align));
    }
    for (tw, prop) in [
        (p.left_tw, "margin-left"),
        (p.first_tw, "text-indent"),
        (p.space_before_tw, "margin-top"),
        (p.after_tw, "margin-bottom"),
    ] {
        if tw != 0 {
            styles.push(format!("{prop}:{}pt", twips_pt(tw)));
        }
    }
    if styles.is_empty() {
        String::new()
    } else {
        format!(" style=\"{}\"", styles.join(";"))
    }
}

/// The HTML of an RTF document: Go `OpenRTFBytes` before the HTML pipeline
/// (the messages are dropped). The sheet names are not used (the signature
/// of the frontend tests).
#[doc(hidden)]
pub fn rtf_html(data: &[u8], _sheets: &[String]) -> Result<Vec<u8>, crate::Error> {
    to_html(data, &mut |_| {}).map_err(|e| crate::Error::other(format!("omnidoc: {e}")))
}
