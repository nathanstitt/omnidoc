//! Font providers: a directory of font files, and the fonts of the
//! operating system.

use std::io::{Read, Seek, SeekFrom};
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

    /// The file that [`Provider::load_styled`] of [`as_provider`] gives for
    /// a family and style, found with no read of the file. The face cache
    /// uses it to share one face for each file, and to apply its budget,
    /// before it reads a file that can be hundreds of megabytes. The
    /// default is [`Located::Unknown`]: the cache then reads the file and
    /// compares its bytes.
    ///
    /// [`as_provider`]: SystemFontProvider::as_provider
    fn locate(&self, family: &str, bold: bool, italic: bool) -> Located {
        let _ = (family, bold, italic);
        Located::Unknown
    }
}

/// A face of a font file, as a provider finds it before it reads it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontId {
    /// The file.
    pub path: PathBuf,
    /// The face in a collection; 0 for a file of one face.
    pub index: u32,
    /// The bytes that the provider gives for the face.
    pub len: u64,
}

/// What [`SystemFontProvider::locate`] finds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Located {
    /// The provider gives this face.
    Found(FontId),
    /// The provider has no face for the family.
    Missing,
    /// The provider cannot tell which file it gives with no read.
    Unknown,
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

impl DiskFontProvider {
    /// The file of a `local()` name: the lowercase name with each
    /// extension, then each file of the directory with no regard to case.
    fn local_path(&self, name: &str) -> Option<PathBuf> {
        if self.dir.as_os_str().is_empty() || name.is_empty() {
            return None;
        }
        let want = to_lower(name.trim());
        if let Some(path) = FONT_EXTS
            .iter()
            .map(|ext| self.dir.join(format!("{want}{ext}")))
            .find(|p| p.is_file())
        {
            return Some(path);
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
            .map(|n| self.dir.join(n))
            .find(|p| p.is_file())
    }

    /// The file for a family and style.
    fn styled_path(&self, family: &str, bold: bool, italic: bool) -> Option<PathBuf> {
        style_candidates(family, bold, italic)
            .iter()
            .find_map(|name| self.local_path(name))
    }
}

impl Provider for DiskFontProvider {
    fn load_styled(&self, family: &str, bold: bool, italic: bool) -> Option<Vec<u8>> {
        std::fs::read(self.styled_path(family, bold, italic)?).ok()
    }
}

impl SystemFontProvider for DiskFontProvider {
    fn load_local(&self, name: &str) -> Option<Vec<u8>> {
        std::fs::read(self.local_path(name)?).ok()
    }

    fn as_provider(&self) -> Option<&dyn Provider> {
        Some(self)
    }

    fn locate(&self, family: &str, bold: bool, italic: bool) -> Located {
        let Some(path) = self.styled_path(family, bold, italic) else {
            return Located::Missing;
        };
        match std::fs::metadata(&path) {
            Ok(m) => Located::Found(FontId {
                path,
                index: 0,
                len: m.len(),
            }),
            Err(_) => Located::Unknown,
        }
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

    /// The file of the first provider that has the family, as
    /// [`Provider::load_styled`] asks them. A provider that cannot tell
    /// makes the answer unknown, since it may have the family.
    fn locate(&self, family: &str, bold: bool, italic: bool) -> Located {
        for p in self.0.iter().filter(|p| p.as_provider().is_some()) {
            match p.locate(family, bold, italic) {
                Located::Missing => {}
                found_or_unknown => return found_or_unknown,
            }
        }
        Located::Missing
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
        // Only the `name` table is read: a face would parse the whole font
        // and hold a second copy of it.
        let Some(declared) = Face::sfnt_family_name(data) else {
            return true;
        };
        if family_matches(&declared, family) {
            return true;
        }
        self.log(|| format!("osfont: {family:?} resolved to {declared:?} ({filename}); rejecting mismatch, falling back"));
        false
    }
}

impl OsFontProvider {
    /// The file and the face in it for a family and style.
    fn find(&self, family: &str, bold: bool, italic: bool) -> Option<(PathBuf, u32)> {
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
        let (source, index) = db.face_source(id)?;
        let fontdb::Source::File(path) = source else {
            return None;
        };
        Some((path, index))
    }
}

impl Provider for OsFontProvider {
    fn load_styled(&self, family: &str, bold: bool, italic: bool) -> Option<Vec<u8>> {
        let (path, index) = self.find(family, bold, italic)?;
        let filename = path.to_string_lossy().into_owned();
        let mut file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(e) => {
                self.log(|| format!("osfont: read {filename:?} for {family:?}: {e}"));
                return None;
            }
        };
        // The callers read the first face of a file, so the face of a
        // collection that the query found becomes a file of its own.
        let Some(data) = collection_face(&mut file, index) else {
            self.log(|| format!("osfont: face {index} of {filename:?} cannot be read"));
            return None;
        };
        self.declares_family(&data, family, &filename)
            .then_some(data)
    }
}

/// Where the face of a font file is, from its header and table directory.
enum FaceDirectory {
    /// The file is not a collection: face 0 is the whole file, of this
    /// length.
    Whole(u64),
    /// A face of a collection: the first 12 bytes of its directory and its
    /// table records.
    Collection { file_len: u64, dir: CollectionDir },
}

struct CollectionDir {
    head: [u8; 12],
    records: Vec<u8>,
}

impl CollectionDir {
    fn header_len(&self) -> usize {
        12 + self.records.len()
    }

    /// The length of the face as a file of its own, each table on a 4-byte
    /// boundary.
    fn size(&self) -> Option<usize> {
        self.records
            .chunks_exact(16)
            .try_fold(self.header_len(), |n, rec| {
                let len = usize::try_from(u32::from_be_bytes([rec[12], rec[13], rec[14], rec[15]]))
                    .ok()?;
                n.checked_add(len.checked_next_multiple_of(4)?)
            })
    }
}

/// Reads the header and the table directory of face `index`; no table.
/// `None` if the face is not there.
fn face_directory<R: Read + Seek>(r: &mut R, index: u32) -> Option<FaceDirectory> {
    let file_len = r.seek(SeekFrom::End(0)).ok()?;
    r.seek(SeekFrom::Start(0)).ok()?;
    let mut head = [0u8; 12];
    if file_len < 12 || r.read_exact(&mut head).is_err() || &head[..4] != b"ttcf" {
        return (index == 0).then_some(FaceDirectory::Whole(file_len));
    }
    let be32 = |b: &[u8], at: usize| u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    if index >= be32(&head, 8) {
        return None;
    }
    let mut word = [0u8; 4];
    r.seek(SeekFrom::Start(12 + 4 * u64::from(index))).ok()?;
    r.read_exact(&mut word).ok()?;
    r.seek(SeekFrom::Start(u64::from(be32(&word, 0)))).ok()?;
    let mut dir = [0u8; 12];
    r.read_exact(&mut dir).ok()?;
    let num_tables = usize::from(u16::from_be_bytes([dir[4], dir[5]]));
    let mut records = vec![0u8; 16 * num_tables];
    r.read_exact(&mut records).ok()?;
    Some(FaceDirectory::Collection {
        file_len,
        dir: CollectionDir { head: dir, records },
    })
}

/// The length of face `index` of a font file as [`collection_face`] gives
/// it, with no read of a table.
fn collection_face_len<R: Read + Seek>(r: &mut R, index: u32) -> Option<u64> {
    match face_directory(r, index)? {
        FaceDirectory::Whole(len) => Some(len),
        FaceDirectory::Collection { dir, .. } => u64::try_from(dir.size()?).ok(),
    }
}

/// The face `index` of a font file as an SFNT of its own. A file that is
/// not a collection (`ttcf`) is its face 0. For a collection, the table
/// directory of the face and its tables are copied to a new file, each
/// table on a 4-byte boundary (OpenType, "Font Collections"). `None` if the
/// face is not there or its directory points past the end of the file.
///
/// Only the tables of the face are read, into the one buffer that is the
/// answer. An emoji collection is about 200 MB: to read the whole file and
/// then copy a face out of it holds two or three copies at one time.
fn collection_face<R: Read + Seek>(r: &mut R, index: u32) -> Option<Vec<u8>> {
    let be32 = |b: &[u8], at: usize| u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    let (file_len, dir) = match face_directory(r, index)? {
        FaceDirectory::Whole(file_len) => {
            r.seek(SeekFrom::Start(0)).ok()?;
            let mut data = Vec::with_capacity(usize::try_from(file_len).ok()?);
            r.read_to_end(&mut data).ok()?;
            return Some(data);
        }
        FaceDirectory::Collection { file_len, dir } => (file_len, dir),
    };
    let header_len = dir.header_len();
    // The size of the answer, so that the buffer grows one time. A table
    // past the end of the file fails below; the file length bounds the
    // allocation for a directory that claims more.
    let cap = dir
        .size()?
        .min(usize::try_from(file_len).ok()?.saturating_add(header_len));
    let mut out = Vec::with_capacity(cap);
    out.extend_from_slice(&dir.head);
    out.resize(header_len, 0);
    for (i, rec) in dir.records.chunks_exact(16).enumerate() {
        let (start, len) = (be32(rec, 8), be32(rec, 12));
        let at = out.len();
        r.seek(SeekFrom::Start(u64::from(start))).ok()?;
        r.by_ref().take(u64::from(len)).read_to_end(&mut out).ok()?;
        if out.len() - at != usize::try_from(len).ok()? {
            return None;
        }
        let entry = &mut out[12 + 16 * i..28 + 16 * i];
        entry[..8].copy_from_slice(&rec[..8]);
        entry[8..12].copy_from_slice(&u32::try_from(at).ok()?.to_be_bytes());
        entry[12..].copy_from_slice(&rec[12..]);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Some(out)
}

impl SystemFontProvider for OsFontProvider {
    /// A `local()` name is a full font name; that lookup is not supported.
    fn load_local(&self, _: &str) -> Option<Vec<u8>> {
        None
    }

    fn as_provider(&self) -> Option<&dyn Provider> {
        Some(self)
    }

    fn locate(&self, family: &str, bold: bool, italic: bool) -> Located {
        let Some((path, index)) = self.find(family, bold, italic) else {
            return Located::Missing;
        };
        let len = std::fs::File::open(&path)
            .ok()
            .and_then(|mut file| collection_face_len(&mut file, index));
        match len {
            Some(len) => Located::Found(FontId { path, index, len }),
            // `load_styled` reports the error that it meets.
            None => Located::Unknown,
        }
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
    use std::io::Cursor;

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
        // The file that `load_styled` reads, found with no read.
        let Located::Found(id) = disk.locate("webfont", true, false) else {
            panic!("webfont not located");
        };
        let data = disk.load_styled("webfont", true, false).unwrap();
        assert_eq!((id.index, id.len), (0, data.len() as u64));
        assert_eq!(std::fs::read(&id.path).unwrap(), data);
        assert_eq!(disk.locate("nope", false, false), Located::Missing);
        let chain = ChainFontProvider(vec![
            std::sync::Arc::new(DiskFontProvider::default()),
            std::sync::Arc::new(disk.clone()),
        ]);
        assert_eq!(chain.locate("webfont", true, false), Located::Found(id));
        assert_eq!(chain.locate("nope", false, false), Located::Missing);
        // A provider that cannot locate makes the answer unknown.
        struct NoLocate;
        impl SystemFontProvider for NoLocate {
            fn load_local(&self, _: &str) -> Option<Vec<u8>> {
                None
            }
            fn as_provider(&self) -> Option<&dyn Provider> {
                Some(self)
            }
        }
        impl Provider for NoLocate {
            fn load_styled(&self, _: &str, _: bool, _: bool) -> Option<Vec<u8>> {
                None
            }
        }
        let chain = ChainFontProvider(vec![
            std::sync::Arc::new(NoLocate),
            std::sync::Arc::new(disk),
        ]);
        assert_eq!(chain.locate("webfont", false, false), Located::Unknown);
    }

    // A request for `Arial` does not give "Arial Unicode MS". The lookup is
    // by the exact family name, so each installed style of Arial is found.
    // Which families are installed depends on the system.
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

    /// A collection of the SFNT files `fonts`, each face with its own copy
    /// of its tables.
    fn make_collection(fonts: &[Vec<u8>]) -> Vec<u8> {
        let mut out = b"ttcf\x00\x01\x00\x00".to_vec();
        out.extend_from_slice(&u32::try_from(fonts.len()).unwrap().to_be_bytes());
        let mut body = Vec::new();
        let first = 12 + 4 * fonts.len();
        for font in fonts {
            let base = first + body.len();
            out.extend_from_slice(&u32::try_from(base).unwrap().to_be_bytes());
            let mut face = font.clone();
            let n = usize::from(u16::from_be_bytes([face[4], face[5]]));
            for i in 0..n {
                let at = 12 + 16 * i + 8;
                let off = u32::from_be_bytes(face[at..at + 4].try_into().unwrap());
                let moved = off + u32::try_from(base).unwrap();
                face[at..at + 4].copy_from_slice(&moved.to_be_bytes());
            }
            body.extend_from_slice(&face);
            body.resize(body.len().next_multiple_of(4), 0);
        }
        out.extend_from_slice(&body);
        out
    }

    fn family_of(data: &[u8]) -> Option<String> {
        Face::load_sfnt(data).ok().and_then(|f| f.family_name())
    }

    // Rule `osfont-ttc-face`: the face of a collection that the query
    // finds is the face that the provider gives, not face 0.
    #[test]
    fn collection_face_is_the_requested_face() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let fonts = [
            std::fs::read(dir.join("testdata/webfont.ttf")).unwrap(),
            std::fs::read(dir.join("../../testdata/wpt/fonts/Ahem.ttf")).unwrap(),
        ];
        let families = fonts.each_ref().map(|f| family_of(f));
        assert_ne!(families[0], families[1]);
        let ttc = make_collection(&fonts);
        let face_of = |data: &[u8], index: u32| collection_face(&mut Cursor::new(data), index);
        for (index, want) in families.iter().enumerate() {
            let face = face_of(&ttc, index as u32).unwrap();
            assert_eq!(&family_of(&face), want, "face {index}");
            assert_eq!(
                collection_face_len(&mut Cursor::new(&ttc), index as u32),
                Some(face.len() as u64),
                "face {index}"
            );
            assert_eq!(
                omnidoc_font::parse_sfnt_tables(&face).unwrap().0,
                omnidoc_font::parse_sfnt_tables(&fonts[index]).unwrap().0,
                "face {index}"
            );
        }
        assert_eq!(face_of(&ttc, 2), None);
        assert_eq!(face_of(&ttc[..40], 1), None, "cut");
        assert_eq!(face_of(&ttc[..ttc.len() - 8], 1), None, "last table cut");
        assert_eq!(face_of(&fonts[0], 0).as_ref(), Some(&fonts[0]));
        assert_eq!(face_of(&fonts[0], 1), None);
        let len_of = |data: &[u8], index| collection_face_len(&mut Cursor::new(data), index);
        assert_eq!(len_of(&fonts[0], 0), Some(fonts[0].len() as u64));
        assert_eq!(len_of(&ttc, 2), None);
    }

    /// The bold face of Helvetica is face 1 of `Helvetica.ttc` on macOS.
    /// Which families are installed depends on the system.
    #[test]
    fn bold_face_of_an_installed_collection() {
        let os = OsFontProvider::new();
        let Some(data) = os.load_styled("Helvetica", true, false) else {
            eprintln!("Helvetica is not installed; skipped");
            return;
        };
        let mut db = fontdb::Database::new();
        db.load_font_data(data);
        let faces: Vec<_> = db.faces().map(|f| f.weight).collect();
        assert_eq!(faces, [fontdb::Weight::BOLD]);
    }

    #[test]
    fn os_provider_miss() {
        let os = OsFontProvider::new();
        assert!(os
            .load_styled("No Such Family 4f1c9", false, false)
            .is_none());
        assert!(os.load_local("Arial").is_none());
        // A family that is installed gives a file that declares that family. Which families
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
