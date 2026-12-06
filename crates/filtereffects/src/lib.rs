//! The grammar of a CSS `filter` value: a list of filter functions (Filter
//! Effects 1 §5). Port of Go `pkg/internal/filtereffects`. The HTML layout
//! and the SVG crate use it; it does no rendering.

use omnidoc_xml::case::to_lower;
use omnidoc_xml::number::parse_float;

/// One filter function, with its argument resolved.
#[derive(Debug, Clone, PartialEq)]
pub enum Function {
    /// `url(...)`: a reference to an SVG `<filter>`. The text is the whole
    /// function, as written.
    Url(String),
    /// `blur()`: the standard deviation in pixels.
    Blur(f64),
    /// `drop-shadow()`. `color` is the colour as written; empty for the
    /// text colour.
    DropShadow {
        dx: f64,
        dy: f64,
        std_deviation: f64,
        color: String,
    },
    /// The colour functions: an amount, where 1 is 100 %.
    Brightness(f64),
    Contrast(f64),
    Grayscale(f64),
    Sepia(f64),
    Saturate(f64),
    Invert(f64),
    Opacity(f64),
    /// `hue-rotate()`: the angle in degrees.
    HueRotate(f64),
}

impl Function {
    /// Reports whether the function reads pixels around each pixel (a blur
    /// or a shadow), so that its result depends on the whole group.
    pub fn is_spatial(&self) -> bool {
        matches!(self, Function::Blur(_) | Function::DropShadow { .. })
    }
}

fn is_separator(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0C | b',')
}

/// Parses a filter value. `resolve` gives the pixels of a length token
/// (`2px`, `1em`); `None` if the token is not a length.
///
/// `Some(vec![])` is `none` or empty text. `None` is a value that is not
/// valid: one bad function makes the whole value invalid.
pub fn parse(value: &str, resolve: &dyn Fn(&str) -> Option<f64>) -> Option<Vec<Function>> {
    let value = value.trim();
    if value.is_empty() || value == "none" {
        return Some(Vec::new());
    }
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if is_separator(bytes[i]) {
            i += 1;
            continue;
        }
        let open = i + value[i..].find('(')?;
        let name = to_lower(value[i..open].trim());
        let (body, end) = read_balanced(value, open)?;
        out.push(parse_one(&name, body, resolve)?);
        i = end;
    }
    (!out.is_empty()).then_some(out)
}

/// The text in the parentheses that open at `open`, and the index after
/// the closing one.
fn read_balanced(s: &str, open: usize) -> Option<(&str, usize)> {
    let mut depth = 0i64;
    for (i, c) in s.bytes().enumerate().skip(open) {
        match c {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&s[open + 1..i], i + 1));
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_one(name: &str, body: &str, resolve: &dyn Fn(&str) -> Option<f64>) -> Option<Function> {
    let amount: fn(f64) -> Function = match name {
        "url" => return (!body.trim().is_empty()).then(|| Function::Url(format!("url({body})"))),
        "blur" => return parse_blur(body, resolve),
        "drop-shadow" => return parse_drop_shadow(body, resolve),
        "hue-rotate" => {
            return one_argument(body, 0.0, parse_angle_degrees).map(Function::HueRotate)
        }
        "brightness" => Function::Brightness,
        "contrast" => Function::Contrast,
        "grayscale" => Function::Grayscale,
        "sepia" => Function::Sepia,
        "saturate" => Function::Saturate,
        "invert" => Function::Invert,
        "opacity" => Function::Opacity,
        _ => return None,
    };
    // A number or a percentage that is not negative; 1 if there is none.
    one_argument(body, 1.0, |s| {
        let n = parse_finite(s.strip_suffix('%').unwrap_or(s))?;
        Some(if s.ends_with('%') { n / 100.0 } else { n }).filter(|n| *n >= 0.0)
    })
    .map(amount)
}

/// The one argument of a function: `default` for no argument, `None` for
/// two or more.
fn one_argument(body: &str, default: f64, parse: impl Fn(&str) -> Option<f64>) -> Option<f64> {
    let body = body.trim();
    if body.is_empty() {
        return Some(default);
    }
    if body.bytes().any(is_separator) {
        return None;
    }
    parse(body)
}

fn parse_blur(body: &str, resolve: &dyn Fn(&str) -> Option<f64>) -> Option<Function> {
    one_argument(body, 0.0, |s| resolve(s).filter(|v| *v >= 0.0)).map(Function::Blur)
}

/// An angle in degrees: `deg`, `grad`, `rad` or `turn`, or a zero with no
/// unit.
fn parse_angle_degrees(s: &str) -> Option<f64> {
    let lower = to_lower(s);
    for (suffix, scale) in [
        ("turn", 360.0),
        ("grad", 360.0 / 400.0),
        ("deg", 1.0),
        ("rad", 180.0 / std::f64::consts::PI),
    ] {
        if let Some(n) = lower.strip_suffix(suffix) {
            return Some(parse_finite(n)? * scale);
        }
    }
    parse_finite(&lower).filter(|n| *n == 0.0)
}

/// `[<color>]? <length>{2,3} [<color>]?`: offsets and an optional blur. A
/// token that is not a length, at the start or at the end, is the colour.
fn parse_drop_shadow(body: &str, resolve: &dyn Fn(&str) -> Option<f64>) -> Option<Function> {
    // A comma is valid only in a colour function.
    if body.contains(',') && !body.contains('(') {
        return None;
    }
    let mut toks = split_tokens(body);
    let mut color = "";
    if resolve(toks.first()?).is_none() {
        color = toks.remove(0);
    } else if toks.len() > 1 && resolve(toks[toks.len() - 1]).is_none() {
        color = toks.pop()?;
    }
    let vals: Vec<f64> = toks.iter().map(|t| resolve(t)).collect::<Option<_>>()?;
    let (dx, dy, std_deviation) = match vals.as_slice() {
        [dx, dy] => (*dx, *dy, 0.0),
        [dx, dy, blur] if *blur >= 0.0 => (*dx, *dy, *blur),
        _ => return None,
    };
    Some(Function::DropShadow {
        dx,
        dy,
        std_deviation,
        color: color.to_string(),
    })
}

/// Splits at spaces and commas that are not in parentheses.
fn split_tokens(body: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0i64, None);
    for (i, c) in body.bytes().enumerate() {
        match c {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        if depth == 0 && is_separator(c) {
            if let Some(s) = start.take() {
                out.push(&body[s..i]);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        out.push(&body[s..]);
    }
    out
}

fn parse_finite(s: &str) -> Option<f64> {
    parse_float(s.trim()).filter(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(tok: &str) -> Option<f64> {
        tok.strip_suffix("px")?.parse().ok()
    }

    // Go TestParse*.
    #[test]
    fn functions() {
        assert_eq!(parse(" none ", &px), Some(vec![]));
        assert_eq!(
            parse(
                "blur(2px) Brightness(50%), hue-rotate(0.5turn) opacity()",
                &px
            ),
            Some(vec![
                Function::Blur(2.0),
                Function::Brightness(0.5),
                Function::HueRotate(180.0),
                Function::Opacity(1.0)
            ])
        );
        assert_eq!(
            parse("drop-shadow(rgb(1, 2, 3) 1px 2px 3px) url( #f )", &px),
            Some(vec![
                Function::DropShadow {
                    dx: 1.0,
                    dy: 2.0,
                    std_deviation: 3.0,
                    color: "rgb(1, 2, 3)".into()
                },
                Function::Url("url( #f )".into())
            ])
        );
        assert_eq!(
            parse("drop-shadow(1px 2px red)", &px),
            Some(vec![Function::DropShadow {
                dx: 1.0,
                dy: 2.0,
                std_deviation: 0.0,
                color: "red".into()
            }])
        );
        for bad in [
            "blur",
            "blur(2)",
            "blur(-1px)",
            "blur(1px 2px)",
            "grayscale(-1)",
            "grayscale(1 2)",
            "hue-rotate(90)",
            "drop-shadow(1px)",
            "drop-shadow(1px, 2px)",
            "drop-shadow(1px 2px -3px)",
            "drop-shadow(red blue 1px 2px)",
            "not-a-function(3)",
            "url()",
            "blur(1px",
            "blur(1px) x",
        ] {
            assert_eq!(parse(bad, &px), None, "{bad}");
        }
        assert!(Function::Blur(1.0).is_spatial() && !Function::Sepia(1.0).is_spatial());
    }
}
