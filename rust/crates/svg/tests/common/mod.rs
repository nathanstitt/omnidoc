//! Code that the differential tests of the cascade and of the scene share:
//! the reader of a Go recording, the text form of a style, and the
//! comparison of two dumps.

#![allow(dead_code)]

use std::fmt::Write;

use omnidoc_render::{FillRule, LineCap, LineJoin, Rgba8};
use omnidoc_svg::cascade::HostElement;
use omnidoc_svg::style::Style;

pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    pub fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }
    pub fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    pub fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        self.take(n)
    }
    pub fn str(&mut self) -> &'a str {
        std::str::from_utf8(self.bytes()).unwrap()
    }
    pub fn list(&mut self) -> Vec<&'a str> {
        (0..self.u32()).map(|_| self.str()).collect()
    }
}

pub fn esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

pub fn rgba(c: Rgba8) -> String {
    format!("{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a)
}

pub fn rule(r: FillRule) -> u8 {
    match r {
        FillRule::NonZero => 0,
        FillRule::EvenOdd => 1,
    }
}

/// The text form of Go `portStyleLine`.
pub fn style_line(s: &Style) -> String {
    let mut b = String::new();
    macro_rules! f {
        ($v:expr) => {
            write!(b, "f:{:016x} ", f64::to_bits($v)).unwrap()
        };
    }
    macro_rules! t {
        ($($arg:tt)*) => {
            write!(b, "[{}] ", esc(&format!($($arg)*))).unwrap()
        };
    }
    let bit = |v: bool| u8::from(v);
    t!("{}{}", bit(s.has_fill), rgba(s.fill));
    t!("{}", s.fill_server);
    f!(s.fill_opacity);
    t!("{}", rule(s.fill_rule));
    t!("{}{}", bit(s.has_stroke), rgba(s.stroke));
    t!("{}", s.stroke_server);
    f!(s.stroke_opacity);
    f!(s.stroke_width);
    let cap = match s.cap {
        LineCap::Butt => 0,
        LineCap::Round => 1,
        LineCap::Square => 2,
    };
    let join = match s.join {
        LineJoin::Miter => 0,
        LineJoin::Round => 1,
        LineJoin::Bevel => 2,
    };
    t!("{cap} {join}");
    f!(s.miter_limit);
    t!("{}", s.dashes.len());
    for d in s.dashes.iter() {
        f!(*d);
    }
    f!(s.dash_offset);
    t!("{}", rgba(s.color));
    f!(s.opacity);
    t!("{}{}{}", bit(s.display), bit(s.visible), rule(s.clip_rule));
    t!("{}", s.clip_path_ref);
    t!("{}", s.mask_ref);
    t!("{}", s.filter_ref);
    t!("{}", s.mask_type.as_str());
    t!("{}", s.overflow.as_str());
    t!("{}", s.marker_start_ref);
    t!("{}", s.marker_mid_ref);
    t!("{}", s.marker_end_ref);
    t!("{}", s.font_family);
    f!(s.font_size_pt);
    t!(
        "{}{}{}",
        bit(s.font_bold),
        bit(s.font_italic),
        s.font_weight
    );
    t!("{}", s.text_anchor.as_str());
    t!("{}", s.direction.as_str());
    t!("{}", s.unicode_bidi.as_str());
    f!(s.letter_spacing_pt);
    f!(s.word_spacing_pt);
    t!("{}", s.dominant_baseline.as_str());
    t!("{}", s.alignment_baseline.as_str());
    t!("{}", s.parent_dominant_baseline.as_str());
    t!("{}", s.parent_alignment_baseline.as_str());
    t!("{}", bit(s.set_dominant_baseline));
    f!(s.baseline_shift_pt);
    t!(
        "{}{}{}",
        bit(s.font_stretch_ignored),
        bit(s.font_variant_ignored),
        bit(s.kerning_ignored)
    );
    t!("{}", s.writing_mode.as_str());
    t!("{}", s.text_orientation.as_str());
    t!("{}{}", rgba(s.fill_rgba()), rgba(s.stroke_rgba()));
    t!("{}", s.decorations.len());
    b
}

/// True if two tokens of a dump agree: the same text; two floats (`f:` and
/// the bits) within `tolerance`, relative to the larger of 1 and the
/// values; or two colours (`c:rrggbbaa`) with each channel within 1.
fn tokens_agree(x: &str, y: &str, tolerance: f64) -> bool {
    if x == y {
        return true;
    }
    let bits = |s: &str| {
        s.strip_prefix("f:")
            .and_then(|h| u64::from_str_radix(h, 16).ok())
            .map(f64::from_bits)
    };
    if let (Some(x), Some(y)) = (bits(x), bits(y)) {
        return (x - y).abs() <= tolerance * x.abs().max(y.abs()).max(1.0);
    }
    let color = |s: &str| {
        s.strip_prefix("c:")
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .map(u32::to_be_bytes)
    };
    match (color(x), color(y)) {
        (Some(x), Some(y)) => x.iter().zip(&y).all(|(a, b)| a.abs_diff(*b) <= 1),
        _ => false,
    }
}

fn lines_agree(a: &str, b: &str, tolerance: f64) -> Result<(), usize> {
    let (ta, tb): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
    let differ = ta
        .iter()
        .zip(&tb)
        .position(|(x, y)| !tokens_agree(x, y, tolerance));
    match differ {
        Some(at) => Err(at),
        None if ta.len() != tb.len() => Err(ta.len().min(tb.len())),
        None => Ok(()),
    }
}

/// Compares two dumps token by token (see `tokens_agree`). The result is
/// the first difference.
pub fn compare(want: &str, got: &str, tolerance: f64) -> Result<(), String> {
    compare_with_rule(want, got, tolerance, &|l| l.to_string(), &mut 0)
}

/// As `compare`, with a named rule: two lines that differ also agree if
/// their forms after `normalize` agree. `rule_count` counts those lines.
pub fn compare_with_rule(
    want: &str,
    got: &str,
    tolerance: f64,
    normalize: &dyn Fn(&str) -> String,
    rule_count: &mut usize,
) -> Result<(), String> {
    if want == got {
        return Ok(());
    }
    let (mut w, mut g) = (want.lines(), got.lines());
    for n in 1.. {
        let (a, b) = match (w.next(), g.next()) {
            (None, None) => break,
            (Some(a), Some(b)) => (a, b),
            (a, b) => return Err(format!("line {n}: go {a:?}, rust {b:?}")),
        };
        if a == b {
            continue;
        }
        let Err(at) = lines_agree(a, b, tolerance) else {
            continue;
        };
        if lines_agree(&normalize(a), &normalize(b), tolerance).is_ok() {
            *rule_count += 1;
            continue;
        }
        let head: String = a.chars().take(60).collect();
        let token = |l: &str| l.split(' ').nth(at).map(str::to_string);
        return Err(format!(
            "line {n} ({head}), field {at}: go {:?}, rust {:?}",
            token(a),
            token(b)
        ));
    }
    Ok(())
}

/// `tag#id.class.class`, as Go `portHost`.
pub fn host_element(text: &str) -> HostElement {
    let mut parts = text.split('.');
    let head = parts.next().unwrap_or_default();
    let (tag, id) = head.split_once('#').unwrap_or((head, ""));
    HostElement {
        tag: tag.to_string(),
        id: id.to_string(),
        classes: parts.map(str::to_string).collect(),
        ..Default::default()
    }
}
