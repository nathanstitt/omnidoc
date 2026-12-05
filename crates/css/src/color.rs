//! The colour grammar: named colours, hex forms, `rgb()`, `rgba()`,
//! `hsl()`, `hsla()` and `color-mix()`. Port of Go `color.go`,
//! `colorspace.go` and `colormix.go`. The SVG crate uses it too, so the
//! engine has one definition of a valid colour.

use omnidoc_gostd::parse_float;
use omnidoc_render::Rgba8;

use crate::token::{TokenKind, Tokenizer};
use crate::util::{has_fold_prefix, split_top_level_commas, trim_func};

/// The CSS named colours (the SVG 1.1 list, `rebeccapurple` and
/// `transparent`), in name order.
const NAMED_COLORS: [(&str, [u8; 4]); 149] = [
    ("aliceblue", [240, 248, 255, 255]),
    ("antiquewhite", [250, 235, 215, 255]),
    ("aqua", [0, 255, 255, 255]),
    ("aquamarine", [127, 255, 212, 255]),
    ("azure", [240, 255, 255, 255]),
    ("beige", [245, 245, 220, 255]),
    ("bisque", [255, 228, 196, 255]),
    ("black", [0, 0, 0, 255]),
    ("blanchedalmond", [255, 235, 205, 255]),
    ("blue", [0, 0, 255, 255]),
    ("blueviolet", [138, 43, 226, 255]),
    ("brown", [165, 42, 42, 255]),
    ("burlywood", [222, 184, 135, 255]),
    ("cadetblue", [95, 158, 160, 255]),
    ("chartreuse", [127, 255, 0, 255]),
    ("chocolate", [210, 105, 30, 255]),
    ("coral", [255, 127, 80, 255]),
    ("cornflowerblue", [100, 149, 237, 255]),
    ("cornsilk", [255, 248, 220, 255]),
    ("crimson", [220, 20, 60, 255]),
    ("cyan", [0, 255, 255, 255]),
    ("darkblue", [0, 0, 139, 255]),
    ("darkcyan", [0, 139, 139, 255]),
    ("darkgoldenrod", [184, 134, 11, 255]),
    ("darkgray", [169, 169, 169, 255]),
    ("darkgreen", [0, 100, 0, 255]),
    ("darkgrey", [169, 169, 169, 255]),
    ("darkkhaki", [189, 183, 107, 255]),
    ("darkmagenta", [139, 0, 139, 255]),
    ("darkolivegreen", [85, 107, 47, 255]),
    ("darkorange", [255, 140, 0, 255]),
    ("darkorchid", [153, 50, 204, 255]),
    ("darkred", [139, 0, 0, 255]),
    ("darksalmon", [233, 150, 122, 255]),
    ("darkseagreen", [143, 188, 143, 255]),
    ("darkslateblue", [72, 61, 139, 255]),
    ("darkslategray", [47, 79, 79, 255]),
    ("darkslategrey", [47, 79, 79, 255]),
    ("darkturquoise", [0, 206, 209, 255]),
    ("darkviolet", [148, 0, 211, 255]),
    ("deeppink", [255, 20, 147, 255]),
    ("deepskyblue", [0, 191, 255, 255]),
    ("dimgray", [105, 105, 105, 255]),
    ("dimgrey", [105, 105, 105, 255]),
    ("dodgerblue", [30, 144, 255, 255]),
    ("firebrick", [178, 34, 34, 255]),
    ("floralwhite", [255, 250, 240, 255]),
    ("forestgreen", [34, 139, 34, 255]),
    ("fuchsia", [255, 0, 255, 255]),
    ("gainsboro", [220, 220, 220, 255]),
    ("ghostwhite", [248, 248, 255, 255]),
    ("gold", [255, 215, 0, 255]),
    ("goldenrod", [218, 165, 32, 255]),
    ("gray", [128, 128, 128, 255]),
    ("green", [0, 128, 0, 255]),
    ("greenyellow", [173, 255, 47, 255]),
    ("grey", [128, 128, 128, 255]),
    ("honeydew", [240, 255, 240, 255]),
    ("hotpink", [255, 105, 180, 255]),
    ("indianred", [205, 92, 92, 255]),
    ("indigo", [75, 0, 130, 255]),
    ("ivory", [255, 255, 240, 255]),
    ("khaki", [240, 230, 140, 255]),
    ("lavender", [230, 230, 250, 255]),
    ("lavenderblush", [255, 240, 245, 255]),
    ("lawngreen", [124, 252, 0, 255]),
    ("lemonchiffon", [255, 250, 205, 255]),
    ("lightblue", [173, 216, 230, 255]),
    ("lightcoral", [240, 128, 128, 255]),
    ("lightcyan", [224, 255, 255, 255]),
    ("lightgoldenrodyellow", [250, 250, 210, 255]),
    ("lightgray", [211, 211, 211, 255]),
    ("lightgreen", [144, 238, 144, 255]),
    ("lightgrey", [211, 211, 211, 255]),
    ("lightpink", [255, 182, 193, 255]),
    ("lightsalmon", [255, 160, 122, 255]),
    ("lightseagreen", [32, 178, 170, 255]),
    ("lightskyblue", [135, 206, 250, 255]),
    ("lightslategray", [119, 136, 153, 255]),
    ("lightslategrey", [119, 136, 153, 255]),
    ("lightsteelblue", [176, 196, 222, 255]),
    ("lightyellow", [255, 255, 224, 255]),
    ("lime", [0, 255, 0, 255]),
    ("limegreen", [50, 205, 50, 255]),
    ("linen", [250, 240, 230, 255]),
    ("magenta", [255, 0, 255, 255]),
    ("maroon", [128, 0, 0, 255]),
    ("mediumaquamarine", [102, 205, 170, 255]),
    ("mediumblue", [0, 0, 205, 255]),
    ("mediumorchid", [186, 85, 211, 255]),
    ("mediumpurple", [147, 112, 219, 255]),
    ("mediumseagreen", [60, 179, 113, 255]),
    ("mediumslateblue", [123, 104, 238, 255]),
    ("mediumspringgreen", [0, 250, 154, 255]),
    ("mediumturquoise", [72, 209, 204, 255]),
    ("mediumvioletred", [199, 21, 133, 255]),
    ("midnightblue", [25, 25, 112, 255]),
    ("mintcream", [245, 255, 250, 255]),
    ("mistyrose", [255, 228, 225, 255]),
    ("moccasin", [255, 228, 181, 255]),
    ("navajowhite", [255, 222, 173, 255]),
    ("navy", [0, 0, 128, 255]),
    ("oldlace", [253, 245, 230, 255]),
    ("olive", [128, 128, 0, 255]),
    ("olivedrab", [107, 142, 35, 255]),
    ("orange", [255, 165, 0, 255]),
    ("orangered", [255, 69, 0, 255]),
    ("orchid", [218, 112, 214, 255]),
    ("palegoldenrod", [238, 232, 170, 255]),
    ("palegreen", [152, 251, 152, 255]),
    ("paleturquoise", [175, 238, 238, 255]),
    ("palevioletred", [219, 112, 147, 255]),
    ("papayawhip", [255, 239, 213, 255]),
    ("peachpuff", [255, 218, 185, 255]),
    ("peru", [205, 133, 63, 255]),
    ("pink", [255, 192, 203, 255]),
    ("plum", [221, 160, 221, 255]),
    ("powderblue", [176, 224, 230, 255]),
    ("purple", [128, 0, 128, 255]),
    ("rebeccapurple", [102, 51, 153, 255]),
    ("red", [255, 0, 0, 255]),
    ("rosybrown", [188, 143, 143, 255]),
    ("royalblue", [65, 105, 225, 255]),
    ("saddlebrown", [139, 69, 19, 255]),
    ("salmon", [250, 128, 114, 255]),
    ("sandybrown", [244, 164, 96, 255]),
    ("seagreen", [46, 139, 87, 255]),
    ("seashell", [255, 245, 238, 255]),
    ("sienna", [160, 82, 45, 255]),
    ("silver", [192, 192, 192, 255]),
    ("skyblue", [135, 206, 235, 255]),
    ("slateblue", [106, 90, 205, 255]),
    ("slategray", [112, 128, 144, 255]),
    ("slategrey", [112, 128, 144, 255]),
    ("snow", [255, 250, 250, 255]),
    ("springgreen", [0, 255, 127, 255]),
    ("steelblue", [70, 130, 180, 255]),
    ("tan", [210, 180, 140, 255]),
    ("teal", [0, 128, 128, 255]),
    ("thistle", [216, 191, 216, 255]),
    ("tomato", [255, 99, 71, 255]),
    ("transparent", [0, 0, 0, 0]),
    ("turquoise", [64, 224, 208, 255]),
    ("violet", [238, 130, 238, 255]),
    ("wheat", [245, 222, 179, 255]),
    ("white", [255, 255, 255, 255]),
    ("whitesmoke", [245, 245, 245, 255]),
    ("yellow", [255, 255, 0, 255]),
    ("yellowgreen", [154, 205, 50, 255]),
];

fn named_color(name: &str) -> Option<Rgba8> {
    let i = NAMED_COLORS
        .binary_search_by(|(n, _)| (*n).cmp(name))
        .ok()?;
    let [r, g, b, a] = NAMED_COLORS[i].1;
    Some(Rgba8::new(r, g, b, a))
}

/// Parses a colour value. The result is not premultiplied.
pub fn parse_color_value(s: &str) -> Option<Rgba8> {
    parse_color_at(s, 0)
}

/// `depth` counts nested `color-mix()` functions.
fn parse_color_at(s: &str, depth: usize) -> Option<Rgba8> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if s.as_bytes()[0] == b'#' {
        return parse_hex_color(&s.as_bytes()[1..]);
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("rgb") || lower.starts_with("hsl") {
        return parse_functional_color(&lower);
    }
    if lower.starts_with("color-mix") {
        return parse_color_mix(&lower, depth).map(FloatRgba::to_rgba);
    }
    named_color(&lower)
}

/// The colour that is the rest of the tokenizer input.
pub(crate) fn parse_color(value: &str) -> Option<Rgba8> {
    parse_color_value(value)
}

/// Reads one colour from the tokenizer and leaves the position after it, for
/// a grammar where a colour is one component of more (a box shadow). If the
/// next tokens are not a colour, the position does not change.
pub(crate) fn parse_color_token(tz: &mut Tokenizer) -> Option<Rgba8> {
    let start = tz.pos;
    let color = (|| {
        let tok = tz.next_non_whitespace();
        if tok.kind == TokenKind::Ident {
            // A function (`rgb(...)`) goes to its closing parenthesis.
            let save = tz.pos;
            if tz.next_non_whitespace().kind == TokenKind::LParen {
                let mut depth = 1;
                while depth > 0 {
                    match tz.next().kind {
                        TokenKind::LParen => depth += 1,
                        TokenKind::RParen => depth -= 1,
                        TokenKind::Eof => return None,
                        _ => {}
                    }
                }
            } else {
                tz.pos = save;
            }
        } else if tok.kind != TokenKind::Hash {
            return None;
        }
        parse_color_value(&tz.src[start..tz.pos])
    })();
    if color.is_none() {
        tz.pos = start;
    }
    color
}

fn hex_nibble(c: u8) -> Option<u8> {
    char::from(c).to_digit(16).map(|v| v as u8)
}

/// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`; `hex` has no `#`.
fn parse_hex_color(hex: &[u8]) -> Option<Rgba8> {
    let mut v = [0u8, 0, 0, 0xFF];
    match hex.len() {
        3 | 4 => {
            for (slot, &c) in v.iter_mut().zip(hex) {
                *slot = hex_nibble(c)? * 0x11;
            }
        }
        6 | 8 => {
            for (slot, pair) in v.iter_mut().zip(hex.chunks_exact(2)) {
                *slot = hex_nibble(pair[0])? << 4 | hex_nibble(pair[1])?;
            }
        }
        _ => return None,
    }
    Some(Rgba8::new(v[0], v[1], v[2], v[3]))
}

/// `rgb()`, `rgba()`, `hsl()` or `hsla()`, in lowercase, with commas or
/// spaces between the components and an optional `/ alpha`.
fn parse_functional_color(s: &str) -> Option<Rgba8> {
    let is_hsl = s.starts_with("hsl");
    let open = s.find('(')?;
    if !s.ends_with(')') {
        return None;
    }
    let mut inner = &s[open + 1..s.len() - 1];
    let mut alpha_part = None;
    if let Some((head, tail)) = inner.split_once('/') {
        inner = head;
        alpha_part = Some(tail.trim());
    }
    let mut fields: Vec<&str> = inner
        .split([',', ' ', '\t', '\n', '\r', '\x0C'])
        .filter(|f| !f.is_empty())
        .collect();
    if let Some(alpha) = alpha_part {
        if alpha.is_empty() {
            return None;
        }
        fields.push(alpha);
    }
    let alpha = match fields.len() {
        3 => 1.0,
        4 => clamp(parse_percent_or_number(fields[3], 1.0)?, 0.0, 1.0),
        _ => return None,
    };
    if is_hsl {
        let h = parse_color_number(fields[0].strip_suffix("deg").unwrap_or(fields[0]));
        let (sat, l) = (parse_percent(fields[1]), parse_percent(fields[2]));
        return Some(hsl_to_rgba(
            h?,
            clamp(sat?, 0.0, 1.0),
            clamp(l?, 0.0, 1.0),
            alpha,
        ));
    }
    let channel = |f: &str| parse_percent_or_number(f, 255.0);
    let (r, g, b) = (channel(fields[0]), channel(fields[1]), channel(fields[2]));
    let byte = |v: f64| clamp(v.round(), 0.0, 255.0) as u8;
    Some(Rgba8::new(
        byte(r?),
        byte(g?),
        byte(b?),
        (alpha * 255.0).round() as u8,
    ))
}

/// A number in the Go float syntax; not NaN and not infinite.
pub(crate) fn parse_color_number(s: &str) -> Option<f64> {
    parse_float(s.trim()).filter(|v| v.is_finite())
}

/// `50%` as 0.5 × `scale`, or a number as it is.
fn parse_percent_or_number(s: &str, scale: f64) -> Option<f64> {
    match s.strip_suffix('%') {
        Some(n) => Some(parse_color_number(n)? / 100.0 * scale),
        None => parse_color_number(s),
    }
}

/// `50%` as 0.5.
fn parse_percent(s: &str) -> Option<f64> {
    Some(parse_color_number(s.strip_suffix('%')?)? / 100.0)
}

fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

fn hsl_to_rgba(h: f64, s: f64, l: f64, alpha: f64) -> Rgba8 {
    let mut h = h % 360.0;
    if h < 0.0 {
        h += 360.0;
    }
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h {
        _ if h < 60.0 => (c, x, 0.0),
        _ if h < 120.0 => (x, c, 0.0),
        _ if h < 180.0 => (0.0, c, x),
        _ if h < 240.0 => (0.0, x, c),
        _ if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let byte = |v: f64| clamp(((v + m) * 255.0).round(), 0.0, 255.0) as u8;
    Rgba8::new(byte(r), byte(g), byte(b), (alpha * 255.0).round() as u8)
}

// Colour spaces (CSS Color 4). sRGB components are in [0, 1].

fn linearize_srgb(c: f64) -> f64 {
    let abs = c.abs();
    if abs <= 0.04045 {
        return c / 12.92;
    }
    libm::pow((abs + 0.055) / 1.055, 2.4).copysign(c)
}

fn encode_srgb(c: f64) -> f64 {
    let abs = c.abs();
    if abs <= 0.0031308 {
        return c * 12.92;
    }
    (1.055 * libm::pow(abs, 1.0 / 2.4) - 0.055).copysign(c)
}

type Triple = [f64; 3];

fn linear_srgb_to_xyz_d65([r, g, b]: Triple) -> Triple {
    [
        0.41239079926595934 * r + 0.357584339383878 * g + 0.1804807884018343 * b,
        0.21263900587151027 * r + 0.715168678767756 * g + 0.07219231536073371 * b,
        0.01933081871559182 * r + 0.11919477979462598 * g + 0.9505321522496607 * b,
    ]
}

fn xyz_d65_to_linear_srgb([x, y, z]: Triple) -> Triple {
    [
        3.2409699419045226 * x - 1.537383177570094 * y - 0.4986107602930034 * z,
        -0.9692436362808796 * x + 1.8759675015077202 * y + 0.04155505740717559 * z,
        0.05563007969699366 * x - 0.20397695888897652 * y + 1.0569715142428786 * z,
    ]
}

const WHITE_D50: Triple = [0.3457 / 0.3585, 1.0, (1.0 - 0.3457 - 0.3585) / 0.3585];

fn xyz_d65_to_d50([x, y, z]: Triple) -> Triple {
    [
        1.0479298208405488 * x + 0.022946793341019088 * y - 0.05019222954313557 * z,
        0.029627815688159344 * x + 0.990434484573249 * y - 0.01707382502938514 * z,
        -0.009243058152591178 * x + 0.015055144896577895 * y + 0.7518742899580008 * z,
    ]
}

fn xyz_d50_to_d65([x, y, z]: Triple) -> Triple {
    [
        0.9554734527042182 * x - 0.023098536874261423 * y + 0.0632593086610217 * z,
        -0.028369706963208136 * x + 1.0099954580058226 * y + 0.021041398966943008 * z,
        0.012314001688319899 * x - 0.020507696433477912 * y + 1.3303659366080753 * z,
    ]
}

const LAB_EPSILON: f64 = 216.0 / 24389.0;
const LAB_KAPPA: f64 = 24389.0 / 27.0;

fn xyz_d50_to_lab([x, y, z]: Triple) -> Triple {
    let f = |t: f64| {
        if t > LAB_EPSILON {
            libm::cbrt(t)
        } else {
            (LAB_KAPPA * t + 16.0) / 116.0
        }
    };
    let (f0, f1, f2) = (
        f(x / WHITE_D50[0]),
        f(y / WHITE_D50[1]),
        f(z / WHITE_D50[2]),
    );
    [116.0 * f1 - 16.0, 500.0 * (f0 - f1), 200.0 * (f1 - f2)]
}

fn lab_to_xyz_d50([l, a, b]: Triple) -> Triple {
    let f1 = (l + 16.0) / 116.0;
    let (f0, f2) = (a / 500.0 + f1, f1 - b / 200.0);
    let inv = |f: f64| {
        let c = f * f * f;
        if c > LAB_EPSILON {
            c
        } else {
            (116.0 * f - 16.0) / LAB_KAPPA
        }
    };
    let y = if l <= LAB_KAPPA * LAB_EPSILON {
        l / LAB_KAPPA
    } else {
        f1 * f1 * f1
    };
    [
        inv(f0) * WHITE_D50[0],
        y * WHITE_D50[1],
        inv(f2) * WHITE_D50[2],
    ]
}

fn xyz_d65_to_oklab([x, y, z]: Triple) -> Triple {
    let c0 = libm::cbrt(0.819022437996703 * x + 0.3619062600528904 * y - 0.1288737815209879 * z);
    let c1 = libm::cbrt(0.0329836539323885 * x + 0.9292868615863434 * y + 0.0361446663506424 * z);
    let c2 = libm::cbrt(0.0481771893596242 * x + 0.2642395317527308 * y + 0.6335478284694309 * z);
    [
        0.210454268309314 * c0 + 0.7936177747023054 * c1 - 0.0040720430116193 * c2,
        1.9779985324311684 * c0 - 2.42859224204858 * c1 + 0.450593709617411 * c2,
        0.0259040424655478 * c0 + 0.7827717124575296 * c1 - 0.8086757549230774 * c2,
    ]
}

fn oklab_to_xyz_d65([l, a, b]: Triple) -> Triple {
    let c0 = l + 0.3963377773761749 * a + 0.2158037573099136 * b;
    let c1 = l - 0.1055613458156586 * a - 0.0638541728258133 * b;
    let c2 = l - 0.0894841775298119 * a - 1.2914855480194092 * b;
    let (l0, l1, l2) = (c0 * c0 * c0, c1 * c1 * c1, c2 * c2 * c2);
    [
        1.2268798758459243 * l0 - 0.5578149944602171 * l1 + 0.2813910456659647 * l2,
        -0.0405757452148008 * l0 + 1.112286803280317 * l1 - 0.0717110580655164 * l2,
        -0.0763729366746601 * l0 - 0.4214933324022432 * l1 + 1.5869240198367816 * l2,
    ]
}

/// (a, b) to (chroma, hue in degrees, 0 to 360).
fn rect_to_polar(a: f64, b: f64) -> (f64, f64) {
    let hue = libm::atan2(b, a) * 180.0 / std::f64::consts::PI;
    (libm::hypot(a, b), if hue < 0.0 { hue + 360.0 } else { hue })
}

fn polar_to_rect(chroma: f64, hue: f64) -> (f64, f64) {
    let rad = hue * std::f64::consts::PI / 180.0;
    (chroma * libm::cos(rad), chroma * libm::sin(rad))
}

/// sRGB to (hue in degrees, saturation, lightness).
fn srgb_to_hsl([r, g, b]: Triple) -> Triple {
    let (max, min) = (r.max(g.max(b)), r.min(g.min(b)));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return [0.0, 0.0, l];
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [h * 60.0, s, l]
}

fn hwb_to_srgb([h, w, bl]: Triple) -> Triple {
    if w + bl >= 1.0 {
        let grey = w / (w + bl);
        return [grey; 3];
    }
    hsl_to_rgb_float([h, 1.0, 0.5]).map(|c| c * (1.0 - w - bl) + w)
}

fn hsl_to_rgb_float([h, s, l]: Triple) -> Triple {
    let h = ((h % 360.0) + 360.0) % 360.0 / 360.0;
    if s == 0.0 {
        return [l; 3];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue = |mut t: f64| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 1.0 / 2.0 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [hue(h + 1.0 / 3.0), hue(h), hue(h - 1.0 / 3.0)]
}

// color-mix() (CSS Color 5).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MixSpace {
    Srgb,
    SrgbLinear,
    Hsl,
    Hwb,
    Lab,
    Lch,
    Oklab,
    Oklch,
    XyzD65,
    XyzD50,
}

impl MixSpace {
    fn lookup(s: &str) -> Option<MixSpace> {
        Some(match s {
            "srgb" => MixSpace::Srgb,
            "srgb-linear" => MixSpace::SrgbLinear,
            "hsl" => MixSpace::Hsl,
            "hwb" => MixSpace::Hwb,
            "lab" => MixSpace::Lab,
            "lch" => MixSpace::Lch,
            "oklab" => MixSpace::Oklab,
            "oklch" => MixSpace::Oklch,
            "xyz" | "xyz-d65" => MixSpace::XyzD65,
            "xyz-d50" => MixSpace::XyzD50,
            _ => return None,
        })
    }

    /// The index of the hue component of a polar space.
    fn hue_channel(self) -> Option<usize> {
        match self {
            MixSpace::Hsl | MixSpace::Hwb => Some(0),
            MixSpace::Lch | MixSpace::Oklch => Some(2),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HueMode {
    Shorter,
    Longer,
    Increasing,
    Decreasing,
}

/// A colour with components in [0, 1], not premultiplied. A nested
/// `color-mix()` gives its result in this form, so that no precision is
/// lost between the levels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct FloatRgba {
    r: f64,
    g: f64,
    b: f64,
    a: f64,
}

/// Go `clamp8`: NaN and negative values give 0.
fn clamp8(v: f64) -> u8 {
    if v.is_nan() || v <= 0.0 {
        0
    } else if v >= 255.0 {
        255
    } else {
        v.round() as u8
    }
}

impl FloatRgba {
    fn to_rgba(self) -> Rgba8 {
        Rgba8::new(
            clamp8(self.r * 255.0),
            clamp8(self.g * 255.0),
            clamp8(self.b * 255.0),
            clamp8(self.a * 255.0),
        )
    }

    fn from_rgba(c: Rgba8) -> FloatRgba {
        let f = |v: u8| f64::from(v) / 255.0;
        FloatRgba {
            r: f(c.r),
            g: f(c.g),
            b: f(c.b),
            a: f(c.a),
        }
    }
}

/// The limit of nested `color-mix()` functions. Go has no limit; its stack
/// grows. Above the limit the value is not a colour.
const MAX_MIX_DEPTH: usize = 64;

/// `color-mix(in <space> [<hue> hue]?, <color> <percent>?, <color> <percent>?)`.
fn parse_color_mix(s: &str, depth: usize) -> Option<FloatRgba> {
    if depth > MAX_MIX_DEPTH {
        return None;
    }
    let inner = trim_func(s, "color-mix")?;
    let parts = split_top_level_commas(inner);
    let [method, first, second] = parts.as_slice() else {
        return None;
    };
    let (space, hue) = parse_interpolation_method(method)?;
    let (c1, p1) = parse_mix_component(first, depth)?;
    let (c2, p2) = parse_mix_component(second, depth)?;
    if [p1, p2]
        .into_iter()
        .flatten()
        .any(|p| !(0.0..=100.0).contains(&p))
    {
        return None;
    }
    // The weight of the second colour, in percent, and the alpha scale for
    // percentages with a sum below 100.
    let mut alpha_scale = 1.0;
    let weight2 = match (p1, p2) {
        (None, None) => 50.0,
        (Some(p1), None) => 100.0 - p1,
        (None, Some(p2)) => p2,
        (Some(p1), Some(p2)) => {
            let sum = p1 + p2;
            if sum == 0.0 {
                return None;
            }
            if sum != 100.0 {
                alpha_scale = (sum / 100.0).min(1.0);
                p2 / sum * 100.0
            } else {
                p2
            }
        }
    };
    Some(mix_colors(c1, c2, weight2 / 100.0, space, hue, alpha_scale))
}

/// Mixes two colours in a space; `t` is the weight of the second. A colour
/// component is weighted by alpha; the hue of a polar space is not.
fn mix_colors(
    c1: FloatRgba,
    c2: FloatRgba,
    t: f64,
    space: MixSpace,
    hue: HueMode,
    alpha_scale: f64,
) -> FloatRgba {
    let (a1, a2) = (c1.a, c2.a);
    let (comp1, comp2) = (to_mix_space(c1, space), to_mix_space(c2, space));
    let out_a = a1 * (1.0 - t) + a2 * t;
    let out: Triple = std::array::from_fn(|i| {
        let (v1, v2) = (comp1[i], comp2[i]);
        if space.hue_channel() == Some(i) {
            interpolate_hue(v1, v2, t, hue)
        } else if out_a == 0.0 {
            v1 * (1.0 - t) + v2 * t
        } else {
            (v1 * a1 * (1.0 - t) + v2 * a2 * t) / out_a
        }
    });
    let mut res = from_mix_space(out, space);
    res.a = clamp(out_a * alpha_scale, 0.0, 1.0);
    res
}

fn normalize_hue(h: f64) -> f64 {
    ((h % 360.0) + 360.0) % 360.0
}

fn interpolate_hue(h1: f64, h2: f64, t: f64, mode: HueMode) -> f64 {
    let (h1, mut h2) = (normalize_hue(h1), normalize_hue(h2));
    let d = h2 - h1;
    match mode {
        HueMode::Shorter if d > 180.0 => h2 -= 360.0,
        HueMode::Shorter if d < -180.0 => h2 += 360.0,
        HueMode::Longer if d > 0.0 && d < 180.0 => h2 -= 360.0,
        HueMode::Longer if d > -180.0 && d <= 0.0 => h2 += 360.0,
        HueMode::Increasing if d < 0.0 => h2 += 360.0,
        HueMode::Decreasing if d > 0.0 => h2 -= 360.0,
        _ => {}
    }
    normalize_hue(h1 * (1.0 - t) + h2 * t)
}

fn to_mix_space(c: FloatRgba, space: MixSpace) -> Triple {
    let rgb = [c.r, c.g, c.b];
    match space {
        MixSpace::Srgb => return rgb,
        MixSpace::Hsl => return srgb_to_hsl(rgb),
        MixSpace::Hwb => {
            let [h, _, _] = srgb_to_hsl(rgb);
            return [h, c.r.min(c.g.min(c.b)), 1.0 - c.r.max(c.g.max(c.b))];
        }
        _ => {}
    }
    let linear = rgb.map(linearize_srgb);
    if space == MixSpace::SrgbLinear {
        return linear;
    }
    let xyz = linear_srgb_to_xyz_d65(linear);
    let polar = |[l, a, b]: Triple| {
        let (chroma, hue) = rect_to_polar(a, b);
        [l, chroma, hue]
    };
    match space {
        MixSpace::XyzD65 => xyz,
        MixSpace::XyzD50 => xyz_d65_to_d50(xyz),
        MixSpace::Lab => xyz_d50_to_lab(xyz_d65_to_d50(xyz)),
        MixSpace::Lch => polar(xyz_d50_to_lab(xyz_d65_to_d50(xyz))),
        MixSpace::Oklab => xyz_d65_to_oklab(xyz),
        _ => polar(xyz_d65_to_oklab(xyz)),
    }
}

fn from_mix_space(v: Triple, space: MixSpace) -> FloatRgba {
    let unit = |x: f64| clamp(x, 0.0, 1.0);
    let rect = |[l, chroma, hue]: Triple| {
        let (a, b) = polar_to_rect(chroma, hue);
        [l, a, b]
    };
    let xyz = match space {
        MixSpace::Srgb => return rgb(v),
        MixSpace::Hsl => return rgb(hsl_to_rgb_float([v[0], unit(v[1]), unit(v[2])])),
        MixSpace::Hwb => return rgb(hwb_to_srgb([v[0], unit(v[1]), unit(v[2])])),
        MixSpace::SrgbLinear => return rgb(v.map(encode_srgb)),
        MixSpace::XyzD65 => v,
        MixSpace::XyzD50 => xyz_d50_to_d65(v),
        MixSpace::Lab => xyz_d50_to_d65(lab_to_xyz_d50(v)),
        MixSpace::Lch => xyz_d50_to_d65(lab_to_xyz_d50(rect(v))),
        MixSpace::Oklab => oklab_to_xyz_d65(v),
        MixSpace::Oklch => oklab_to_xyz_d65(rect(v)),
    };
    rgb(xyz_d65_to_linear_srgb(xyz).map(encode_srgb))
}

fn rgb([r, g, b]: Triple) -> FloatRgba {
    FloatRgba { r, g, b, a: 1.0 }
}

/// `in <space>` or `in <polar space> <mode> hue`.
fn parse_interpolation_method(s: &str) -> Option<(MixSpace, HueMode)> {
    let lower = s.to_ascii_lowercase();
    let fields: Vec<&str> = lower.split_whitespace().collect();
    if fields.len() < 2 || fields[0] != "in" {
        return None;
    }
    let space = MixSpace::lookup(fields[1])?;
    match fields.as_slice() {
        [_, _] => Some((space, HueMode::Shorter)),
        [_, _, mode, "hue"] if space.hue_channel().is_some() => Some((
            space,
            match *mode {
                "shorter" => HueMode::Shorter,
                "longer" => HueMode::Longer,
                "increasing" => HueMode::Increasing,
                "decreasing" => HueMode::Decreasing,
                _ => return None,
            },
        )),
        _ => None,
    }
}

/// One `<color> <percent>?` operand (the percentage can be first): the
/// colour, and the percentage if there is one.
fn parse_mix_component(s: &str, depth: usize) -> Option<(FloatRgba, Option<f64>)> {
    let s = s.trim();
    let mut pct = None;
    let mut colour_parts: Vec<&str> = Vec::new();
    // The fields between whitespace that is not in parentheses.
    let (mut paren_depth, mut field_start) = (0i64, None);
    for (i, ch) in s.bytes().chain(std::iter::once(b' ')).enumerate() {
        let at_end = i == s.len();
        if !at_end {
            match ch {
                b'(' => paren_depth += 1,
                b')' => paren_depth -= 1,
                _ => {}
            }
        }
        let is_sep =
            at_end || (paren_depth == 0 && matches!(ch, b' ' | b'\t' | b'\n' | b'\r' | 0x0C));
        if !is_sep {
            field_start.get_or_insert(i);
            continue;
        }
        if let Some(start) = field_start.take() {
            let field = &s[start..i];
            match parse_percent(field) {
                Some(v) if pct.is_none() => pct = Some(v * 100.0),
                _ => colour_parts.push(field),
            }
        }
    }
    if colour_parts.is_empty() {
        return None;
    }
    let joined = colour_parts.join(" ");
    let colour = if has_fold_prefix(&joined, "color-mix") {
        parse_color_mix(&joined, depth + 1)?
    } else {
        FloatRgba::from_rgba(parse_color_at(&joined, depth + 1)?)
    };
    Some((colour, pct))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(s: &str) -> Option<[u8; 4]> {
        parse_color_value(s).map(|c| [c.r, c.g, c.b, c.a])
    }

    // Go TestParseColorValue*, TestParseHexColor*.
    #[test]
    fn simple_colors() {
        assert_eq!(c(" Red "), Some([255, 0, 0, 255]));
        assert_eq!(c("rebeccapurple"), Some([0x66, 0x33, 0x99, 255]));
        assert_eq!(c("transparent"), Some([0, 0, 0, 0]));
        assert_eq!(c("#abc"), Some([0xAA, 0xBB, 0xCC, 255]));
        assert_eq!(c("#abcd"), Some([0xAA, 0xBB, 0xCC, 0xDD]));
        assert_eq!(c("#000000e6"), Some([0, 0, 0, 0xE6]));
        assert_eq!(c("#12345"), None);
        assert_eq!(c("#ggg"), None);
        assert_eq!(c("#\u{e9}a"), None);
        assert_eq!(c("notacolor"), None);
        assert_eq!(c(""), None);
    }

    // Go TestParseFunctionalColor*.
    #[test]
    fn functional_colors() {
        assert_eq!(c("rgb(79 156 255 / 35%)"), Some([79, 156, 255, 89]));
        assert_eq!(c("RGBA(0,0,0,0.9)"), Some([0, 0, 0, 230]));
        assert_eq!(c("rgb(100%, 50%, 300)"), Some([255, 128, 255, 255]));
        assert_eq!(c("hsl(210,100%,50%)"), Some([0, 128, 255, 255]));
        assert_eq!(c("hsl(-150deg 100% 50% / 2)"), Some([0, 128, 255, 255]));
        assert_eq!(c("rgb(1 2)"), None);
        assert_eq!(c("rgb(1 2 3 /)"), None);
        assert_eq!(c("rgb(1 2 x)"), None);
        assert_eq!(c("rgb(1 2 nan)"), None);
        assert_eq!(c("hsl(0 50 50%)"), None);
        assert_eq!(c("rgb(1,2,3"), None);
    }

    // Go TestColorMix*.
    #[test]
    fn color_mix() {
        assert_eq!(c("color-mix(in srgb, red, blue)"), Some([128, 0, 128, 255]));
        assert_eq!(
            c("color-mix(in srgb, red 25%, blue)"),
            Some([64, 0, 191, 255])
        );
        assert_eq!(
            c("color-mix(in srgb, 25% red, 25% blue)"),
            Some([128, 0, 128, 128])
        );
        assert_eq!(
            c("color-mix(in srgb, red, transparent)"),
            Some([255, 0, 0, 128])
        );
        assert_eq!(c("color-mix(in hsl, red, blue)"), Some([255, 0, 255, 255]));
        assert_eq!(
            c("color-mix(in hsl longer hue, red, blue)"),
            Some([0, 255, 0, 255])
        );
        assert_eq!(
            c("color-mix(in srgb, color-mix(in srgb, red, blue), white)"),
            Some([191, 128, 191, 255])
        );
        for bad in [
            "color-mix(red, blue)",
            "color-mix(in srgb, red)",
            "color-mix(in srgb, red, blue, green)",
            "color-mix(in bogusspace, red, blue)",
            "color-mix(in srgb longer hue, red, blue)",
            "color-mix(in srgb, red 150%, blue)",
            "color-mix(in srgb, red 0%, blue 0%)",
            "color-mix(in srgb, notacolor, blue)",
            "color-mix(in srgb)",
        ] {
            assert_eq!(c(bad), None, "{bad}");
        }
        let deep = format!(
            "{}red{}",
            "color-mix(in srgb, red, ".repeat(100),
            ")".repeat(100)
        );
        assert_eq!(c(&deep), None);
    }

    #[test]
    fn colour_token() {
        let mut tz = Tokenizer::new(" rgb(1, 2, 3) 4px");
        assert_eq!(parse_color_token(&mut tz).map(|c| c.g), Some(2));
        assert_eq!(tz.rest(), " 4px");
        let mut tz = Tokenizer::new("#fff red");
        assert!(parse_color_token(&mut tz).is_some());
        assert_eq!(tz.rest(), " red");
        let mut tz = Tokenizer::new("4px red");
        assert!(parse_color_token(&mut tz).is_none());
        assert_eq!(tz.pos, 0);
        let mut tz = Tokenizer::new("bogus(1");
        assert!(parse_color_token(&mut tz).is_none());
        assert_eq!(tz.pos, 0);
    }

    #[test]
    fn spaces_round_trip() {
        let c = FloatRgba {
            r: 0.2,
            g: 0.5,
            b: 0.9,
            a: 1.0,
        };
        for space in [
            MixSpace::Srgb,
            MixSpace::SrgbLinear,
            MixSpace::Hsl,
            MixSpace::Hwb,
            MixSpace::Lab,
            MixSpace::Lch,
            MixSpace::Oklab,
            MixSpace::Oklch,
            MixSpace::XyzD65,
            MixSpace::XyzD50,
        ] {
            let back = from_mix_space(to_mix_space(c, space), space);
            for (x, y) in [(back.r, c.r), (back.g, c.g), (back.b, c.b)] {
                assert!((x - y).abs() < 1e-6, "{space:?}: {x} {y}");
            }
        }
    }
}
