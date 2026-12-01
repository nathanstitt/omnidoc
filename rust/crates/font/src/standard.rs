//! The bundled substitute fonts for the PDF standard fonts and the CSS
//! generic families, and the script fallbacks. Port of Go
//! `standard/standard.go`.
//!
//! PORT-NOTE: the font files are read from the Go tree until the cut-over;
//! then they move here. The Go fonts (the Greek and Cyrillic fallback) come
//! from the Go module `golang.org/x/image`, so their files are in `assets/`.

use crate::ProgramKind;

/// A bundled font.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Substitute {
    pub name: &'static str,
    pub data: &'static [u8],
    pub kind: ProgramKind,
}

macro_rules! bundled {
    ($name:literal, $file:literal, $kind:ident) => {
        Substitute {
            name: $name,
            data: include_bytes!(concat!(
                "../../../../pkg/internal/font/standard/fonts/",
                $file
            )),
            kind: ProgramKind::$kind,
        }
    };
}

macro_rules! gofont {
    ($name:literal, $file:literal) => {
        Substitute {
            name: $name,
            data: include_bytes!(concat!("../assets/gofont/", $file)),
            kind: ProgramKind::TrueType,
        }
    };
}

/// Regular, bold, italic, bold italic.
type Family = [Substitute; 4];

const HEROS: Family = [
    bundled!("TeXGyreHeros-Regular", "TeXGyreHeros-Regular.pfb", Type1),
    bundled!("TeXGyreHeros-Bold", "TeXGyreHeros-Bold.pfb", Type1),
    bundled!("TeXGyreHeros-Italic", "TeXGyreHeros-Italic.pfb", Type1),
    bundled!(
        "TeXGyreHeros-BoldItalic",
        "TeXGyreHeros-BoldItalic.pfb",
        Type1
    ),
];
const TERMES: Family = [
    bundled!("TeXGyreTermes-Regular", "TeXGyreTermes-Regular.pfb", Type1),
    bundled!("TeXGyreTermes-Bold", "TeXGyreTermes-Bold.pfb", Type1),
    bundled!("TeXGyreTermes-Italic", "TeXGyreTermes-Italic.pfb", Type1),
    bundled!(
        "TeXGyreTermes-BoldItalic",
        "TeXGyreTermes-BoldItalic.pfb",
        Type1
    ),
];
// No italic is bundled for the monospace family.
const INCONSOLATA: Substitute =
    bundled!("Inconsolata-Regular", "Inconsolata-Regular.ttf", TrueType);
const INCONSOLATA_BOLD: Substitute = bundled!("Inconsolata-Bold", "Inconsolata-Bold.ttf", TrueType);
const MONO: Family = [INCONSOLATA, INCONSOLATA_BOLD, INCONSOLATA, INCONSOLATA_BOLD];
const HEBREW: Substitute = bundled!(
    "NotoSansHebrew-Regular",
    "NotoSansHebrew-Regular.ttf",
    TrueType
);
const ARABIC: Substitute = bundled!(
    "NotoNaskhArabic-Regular",
    "NotoNaskhArabic-Regular.ttf",
    TrueType
);
const GREEK_CYRILLIC: Family = [
    gofont!("Go-Regular", "Go-Regular.ttf"),
    gofont!("Go-Bold", "Go-Bold.ttf"),
    gofont!("Go-Italic", "Go-Italic.ttf"),
    gofont!("Go-BoldItalic", "Go-Bold-Italic.ttf"),
];

fn pick(family: &Family, bold: bool, italic: bool) -> Substitute {
    family[usize::from(bold) + 2 * usize::from(italic)]
}

/// The bundled font for a script that the Latin substitutes do not have.
pub fn script_fallback(r: u32, bold: bool, italic: bool) -> Option<Substitute> {
    match r {
        0x0590..=0x05FF | 0xFB1D..=0xFB4F => Some(HEBREW),
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => {
            Some(ARABIC)
        }
        // Greek and Coptic, then Cyrillic.
        0x0370..=0x04FF => Some(pick(&GREEK_CYRILLIC, bold, italic)),
        _ => None,
    }
}

/// The substitute for a base font name, with the style from the name.
pub fn lookup(base_font: &str) -> Option<Substitute> {
    let n = canonical(base_font);
    lookup_styled(
        base_font,
        n.contains("bold"),
        n.contains("italic") || n.contains("oblique"),
    )
}

/// The substitute for a base font name or CSS generic family.
pub fn lookup_styled(base_font: &str, bold: bool, italic: bool) -> Option<Substitute> {
    let name = canonical(base_font);
    let starts = |prefixes: &[&str]| prefixes.iter().any(|p| name.starts_with(p));
    let family = match name.as_str() {
        "serif" | "cursive" | "fantasy" => &TERMES,
        "sans-serif" | "system-ui" | "ui-sans-serif" => &HEROS,
        "monospace" | "ui-monospace" => &MONO,
        _ if starts(&["courier", "consolas", "inconsolata"]) => &MONO,
        _ if starts(&["times", "cambria", "georgia", "texgyretermes"]) => &TERMES,
        _ if starts(&[
            "helvetica",
            "arial",
            "calibri",
            "segoeui",
            "verdana",
            "texgyreheros",
        ]) =>
        {
            &HEROS
        }
        _ => return None,
    };
    Some(pick(family, bold, italic))
}

/// The name with no subset tag (`ABCDEF+`) and no spaces, in lower case.
pub(crate) fn canonical(base_font: &str) -> String {
    let s = match base_font.find('+') {
        Some(6) => &base_font[7..],
        _ => base_font,
    };
    // Go `strings.ToLower` is Unicode lower case.
    s.replace(' ', "").to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookups() {
        assert_eq!(
            lookup("Helvetica-BoldOblique").unwrap().name,
            "TeXGyreHeros-BoldItalic"
        );
        assert_eq!(
            lookup("ABCDEF+Times New Roman,Italic").unwrap().name,
            "TeXGyreTermes-Italic"
        );
        assert_eq!(
            lookup("Courier-Oblique").unwrap().name,
            "Inconsolata-Regular"
        );
        assert_eq!(
            lookup_styled("sans-serif", true, false).unwrap().name,
            "TeXGyreHeros-Bold"
        );
        assert!(lookup("Symbol").is_none());
        assert_eq!(
            script_fallback(0x5D0, true, true).unwrap().name,
            "NotoSansHebrew-Regular"
        );
        assert_eq!(
            script_fallback(0x410, true, true).unwrap().name,
            "Go-BoldItalic"
        );
        assert!(script_fallback(0x41, false, false).is_none());
    }
}
