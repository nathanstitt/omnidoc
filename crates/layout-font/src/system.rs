//! Font providers: a directory of font files, and the fonts of the
//! operating system. Port of Go `system.go` and `osfont.go`.

use std::path::PathBuf;

use omnidoc_font::{Face, Provider};
use omnidoc_xml::case::to_lower;

/// Gives font files for the `local()` sources of `@font-face` rules. A
/// provider that can also find a family by name and style gives itself in
/// [`SystemFontProvider::as_provider`].
pub trait SystemFontProvider: Send + Sync {
    /// The bytes of the font with a name (a `local()` name).
    fn load_local(&self, name: &str) -> Option<Vec<u8>>;

    /// The family lookup of the provider, if it has one.
    fn as_provider(&self) -> Option<&dyn Provider> {
        None
    }
}

/// The font file extensions, in the order in which a name is tried.
pub(crate) const FONT_EXTS: [&str; 4] = [".ttf", ".otf", ".woff2", ".woff"];

/// The extension of a file name, with its point, in lowercase.
pub(crate) fn extension(name: &str) -> String {
    name.rfind('.')
        .map_or(String::new(), |i| to_lower(&name[i..]))
}

/// Font files in one directory, by file name with no extension and no
/// regard to case: `Open Sans.ttf` is the family `Open Sans`, and
/// `Open Sans-Bold.ttf` is its bold face.
#[derive(Debug, Clone, Default)]
pub struct DiskFontProvider {
    pub dir: PathBuf,
}

/// The file names to try for a family and style, the best first. The
/// regular face is the last.
fn style_candidates(family: &str, bold: bool, italic: bool) -> Vec<String> {
    let f = family.trim();
    let suffixes: &[&str] = match (bold, italic) {
        (true, true) => &["-BoldItalic", "-BoldOblique", "-Bold", "-Italic", ""],
        (true, false) => &["-Bold", ""],
        (false, true) => &["-Italic", "-Oblique", ""],
        (false, false) => &[""],
    };
    suffixes.iter().map(|s| format!("{f}{s}")).collect()
}

impl Provider for DiskFontProvider {
    fn load_styled(&self, family: &str, bold: bool, italic: bool) -> Option<Vec<u8>> {
        style_candidates(family, bold, italic)
            .iter()
            .find_map(|name| self.load_local(name))
    }
}

impl SystemFontProvider for DiskFontProvider {
    fn load_local(&self, name: &str) -> Option<Vec<u8>> {
        if self.dir.as_os_str().is_empty() || name.is_empty() {
            return None;
        }
        let want = to_lower(name.trim());
        // The lowercase name with each extension, then each file of the
        // directory with no regard to case.
        if let Some(data) = FONT_EXTS
            .iter()
            .find_map(|ext| std::fs::read(self.dir.join(format!("{want}{ext}"))).ok())
        {
            return Some(data);
        }
        let mut names: Vec<String> = std::fs::read_dir(&self.dir)
            .ok()?
            .filter_map(|e| e.ok())
            .filter(|e| !e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();
        names
            .iter()
            .filter(|n| to_lower(n.rfind('.').map_or(n.as_str(), |i| &n[..i])) == want)
            .find_map(|n| std::fs::read(self.dir.join(n)).ok())
    }

    fn as_provider(&self) -> Option<&dyn Provider> {
        Some(self)
    }
}

/// Several providers, asked in order: the first that has a font gives it.
/// The family lookup asks each provider that has one.
pub struct ChainFontProvider(pub Vec<std::sync::Arc<dyn SystemFontProvider>>);

impl Provider for ChainFontProvider {
    fn load_styled(&self, family: &str, bold: bool, italic: bool) -> Option<Vec<u8>> {
        self.0
            .iter()
            .filter_map(|p| p.as_provider())
            .find_map(|p| p.load_styled(family, bold, italic))
    }
}

impl SystemFontProvider for ChainFontProvider {
    fn load_local(&self, name: &str) -> Option<Vec<u8>> {
        self.0.iter().find_map(|p| p.load_local(name))
    }

    fn as_provider(&self) -> Option<&dyn Provider> {
        Some(self)
    }
}

/// The fonts that are installed on the system. The font list is made at
/// the first lookup, one time for each process.
#[derive(Default)]
pub struct OsFontProvider;

impl OsFontProvider {
    pub fn new() -> OsFontProvider {
        OsFontProvider
    }

    fn log(&self, message: impl FnOnce() -> String) {
        tracing::warn!("{}", message());
    }

    /// Reports whether a font file is the family that was requested. A
    /// file whose name cannot be read is accepted.
    fn declares_family(&self, data: &[u8], family: &str, filename: &str) -> bool {
        let Some(declared) = Face::load_sfnt(data).ok().and_then(|f| f.family_name()) else {
            return true;
        };
        if family_matches(&declared, family) {
            return true;
        }
        self.log(|| format!("osfont: {family:?} resolved to {declared:?} ({filename}); rejecting mismatch, falling back"));
        false
    }
}

impl Provider for OsFontProvider {
    fn load_styled(&self, family: &str, bold: bool, italic: bool) -> Option<Vec<u8>> {
        let db = crate::scan::system_fonts();
        // A family name has no case.
        let wanted = to_lower(family.trim());
        let name = db
            .faces()
            .flat_map(|f| &f.families)
            .map(|(n, _)| n)
            .find(|n| to_lower(n) == wanted)?;
        let id = db.query(&fontdb::Query {
            families: &[fontdb::Family::Name(name)],
            weight: if bold {
                fontdb::Weight::BOLD
            } else {
                fontdb::Weight::NORMAL
            },
            stretch: fontdb::Stretch::Normal,
            style: if italic {
                fontdb::Style::Italic
            } else {
                fontdb::Style::Normal
            },
        })?;
        let (source, _) = db.face_source(id)?;
        let fontdb::Source::File(path) = source else {
            return None;
        };
        let filename = path.to_string_lossy().into_owned();
        let data = match std::fs::read(&path) {
            Ok(data) => data,
            Err(e) => {
                self.log(|| format!("osfont: read {filename:?} for {family:?}: {e}"));
                return None;
            }
        };
        self.declares_family(&data, family, &filename)
            .then_some(data)
    }
}

impl SystemFontProvider for OsFontProvider {
    /// A `local()` name is a full font name; that lookup is not supported.
    fn load_local(&self, _: &str) -> Option<Vec<u8>> {
        None
    }

    fn as_provider(&self) -> Option<&dyn Provider> {
        Some(self)
    }
}

/// The words of a style in a family name, the longer before the shorter
/// that it starts with.
const STYLE_WORDS: [&str; 34] = [
    "ultracondensed",
    "extracondensed",
    "semicondensed",
    "condensed",
    "ultraexpanded",
    "extraexpanded",
    "semiexpanded",
    "expanded",
    "extralight",
    "ultralight",
    "semilight",
    "light",
    "extrabold",
    "ultrabold",
    "semibold",
    "demibold",
    "bold",
    "extrablack",
    "ultrablack",
    "black",
    "heavy",
    "medium",
    "regular",
    "normal",
    "book",
    "roman",
    "thin",
    "hairline",
    "italic",
    "oblique",
    "slanted",
    "display",
    "text",
    "caption",
];

/// A name with no case, space, `-` or `_`.
fn normalize_family_name(s: &str) -> String {
    to_lower(s.trim())
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_'))
        .collect()
}

/// Reports whether the family that a font file declares is the family
/// that was requested: the same name, or the name and style words after it
/// (`Barlow Condensed SemiBold` for `Barlow Condensed`).
pub(crate) fn family_matches(declared: &str, want: &str) -> bool {
    let (d, w) = (normalize_family_name(declared), normalize_family_name(want));
    if d.is_empty() || w.is_empty() {
        return false;
    }
    let Some(mut rest) = d.strip_prefix(w.as_str()) else {
        return false;
    };
    while !rest.is_empty() {
        match STYLE_WORDS.iter().find_map(|word| rest.strip_prefix(word)) {
            Some(after) => rest = after,
            None => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_asks_in_order() {
        let root = std::env::temp_dir().join(format!("omnidoc-chain-{}", std::process::id()));
        let (one, two) = (root.join("one"), root.join("two"));
        std::fs::create_dir_all(&one).unwrap();
        std::fs::create_dir_all(&two).unwrap();
        std::fs::write(one.join("Both.ttf"), b"one").unwrap();
        std::fs::write(two.join("Both.ttf"), b"two").unwrap();
        std::fs::write(two.join("Second-Bold.ttf"), b"bold").unwrap();
        let chain = ChainFontProvider(vec![
            std::sync::Arc::new(DiskFontProvider { dir: one }),
            std::sync::Arc::new(DiskFontProvider { dir: two }),
        ]);
        assert_eq!(chain.load_local("both").as_deref(), Some(&b"one"[..]));
        assert_eq!(
            chain
                .as_provider()
                .unwrap()
                .load_styled("Second", true, false)
                .as_deref(),
            Some(&b"bold"[..])
        );
        assert_eq!(chain.load_local("none"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    // Go TestFamilyMatches, TestNormalizeFamilyName.
    #[test]
    fn family_names() {
        assert_eq!(
            normalize_family_name("  Open-Sans_Condensed "),
            "opensanscondensed"
        );
        assert!(family_matches("Arial", "arial"));
        assert!(family_matches(
            "Barlow Condensed SemiBold",
            "Barlow Condensed"
        ));
        assert!(family_matches("Noto Sans Bold Italic", "Noto Sans"));
        assert!(!family_matches("Arial Unicode MS", "Arial"));
        assert!(!family_matches("Helvetica", "Arial"));
        assert!(!family_matches("", "Arial") && !family_matches("Arial", ""));
    }

    // Go TestDiskFontProvider*.
    #[test]
    fn disk_provider() {
        assert_eq!(
            style_candidates(" A ", true, true),
            ["A-BoldItalic", "A-BoldOblique", "A-Bold", "A-Italic", "A"]
        );
        assert_eq!(
            style_candidates("A", false, true),
            ["A-Italic", "A-Oblique", "A"]
        );
        let fonts = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata"));
        let disk = DiskFontProvider { dir: fonts };
        assert!(disk.load_local("WebFont").is_some());
        assert!(disk.load_local("nope").is_none() && disk.load_local("").is_none());
        // No bold file: the regular face is the answer.
        assert_eq!(
            disk.load_styled("webfont", true, false),
            disk.load_local("webfont")
        );
        assert!(DiskFontProvider::default().load_local("webfont").is_none());
        assert_eq!(extension("A.TTF"), ".ttf");
    }

    // Go `sysfont` gave "Arial Unicode MS" for `Arial` on macOS, the family
    // check rejected it, and Go fell back although Arial was installed.
    // The lookup is by the exact family name, so each installed style of
    // Arial is found. Which families are installed depends on the system.
    #[test]
    fn arial_is_not_arial_unicode() {
        let os = OsFontProvider::new();
        let db = crate::scan::system_fonts();
        let installed = |family: &str| {
            db.faces()
                .flat_map(|f| &f.families)
                .any(|(n, _)| n == family)
        };
        if !installed("Arial") {
            eprintln!("Arial is not installed; skipped");
            return;
        }
        for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
            let data = os
                .load_styled("Arial", bold, italic)
                .unwrap_or_else(|| panic!("Arial bold={bold} italic={italic}"));
            let declared = Face::load_sfnt(&data).ok().and_then(|f| f.family_name());
            assert_eq!(
                declared.as_deref(),
                Some("Arial"),
                "bold={bold} italic={italic}"
            );
        }
    }

    // Go TestOSFontProviderMissReturnsFalse.
    #[test]
    fn os_provider_miss() {
        let os = OsFontProvider::new();
        assert!(os
            .load_styled("No Such Family 4f1c9", false, false)
            .is_none());
        assert!(os.load_local("Arial").is_none());
        // Go TestOSFontProviderResolvesInstalledFont: a family that is
        // installed gives a file that declares that family. Which families
        // are installed depends on the system.
        for family in ["Helvetica", "DejaVu Sans", "Arial", "Liberation Sans"] {
            if let Some(data) = os.load_styled(&family.to_uppercase(), false, false) {
                let declared = Face::load_sfnt(&data).ok().and_then(|f| f.family_name());
                assert!(
                    declared.is_none_or(|d| family_matches(&d, family)),
                    "{family}"
                );
            }
        }
    }
}
