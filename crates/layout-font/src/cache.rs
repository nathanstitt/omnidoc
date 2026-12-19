//! The face cache.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use omnidoc_css::FontFace;
use omnidoc_font::{Face, Style};
use omnidoc_render::ErrorChain;
use omnidoc_resource::ResourceLoader;
use omnidoc_xml::case::to_lower;

use crate::system::{extension, FontId, Located, SystemFontProvider, FONT_EXTS};

type Entry = Option<Arc<Face>>;

#[derive(Default)]
struct State {
    /// By (family key, style). A key with a `\0` prefix is an internal
    /// lookup (one family, an installed family, a bundled script face).
    faces: HashMap<(String, Style), Entry>,
    /// By (character, family list, style).
    fallbacks: HashMap<(char, String, Style), Entry>,
    fallback_dir: Option<PathBuf>,
    /// The faces of the fallback directory; `None` until it is read.
    dir_faces: Option<Vec<Arc<Face>>>,
    /// Each face that the font provider gave, one for each file. A family
    /// with no bold or italic file gives the same file for each style, and
    /// the same family is looked up by name and as a fallback: these
    /// lookups share one face, so the memory is one copy of each file that
    /// was used, not one for each lookup.
    provider_faces: Vec<Arc<Face>>,
    /// The most bytes of font files that the faces of the provider may
    /// hold; see [`FaceCache::set_provider_budget`].
    provider_budget: usize,
    /// The bytes of font files that `provider_faces` hold.
    provider_bytes: usize,
    /// The face of each file that the provider located before the read.
    located: HashMap<FontId, Arc<Face>>,
    /// Located files that are not read again: over the budget (logged one
    /// time), not given by the provider, or not a font.
    unusable: HashSet<FontId>,
    /// Files that the provider could not locate and that were over the
    /// budget, by length and a hash of their bytes.
    skipped_content: HashSet<(usize, u64)>,
}

fn content_hash(data: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut h);
    h.finish()
}

/// The default of [`FaceCache::set_provider_budget`]: 512 MiB. It holds
/// the largest emoji font of a common system (Apple Color Emoji, 192 MB)
/// and about five large CJK collections beside it (STHeiti, Apple SD
/// Gothic Neo and Songti on macOS are 55 to 67 MB each), which is more
/// scripts than a normal document has. It stops a document that names
/// every installed family from loading every font of the system.
pub const DEFAULT_PROVIDER_BUDGET: usize = 512 << 20;

/// Resolves a family name and a style to a face, and keeps the answer (a
/// miss too). It is safe to use from more than one thread.
pub struct FaceCache {
    state: Mutex<State>,
    /// The `@font-face` rules, by family in lowercase.
    font_faces: HashMap<String, Vec<FontFace>>,
    loader: Option<Arc<dyn ResourceLoader>>,
    sys: Option<Arc<dyn SystemFontProvider>>,
}

fn normalize_family(s: &str) -> String {
    to_lower(s.trim())
}

/// The family used if no family of a list gives a face.
const DEFAULT_FALLBACK_FAMILY: &str = "serif";

/// Installed families that are tried for a character that no other face
/// has, in order.
const SYSTEM_FALLBACK_FAMILIES: [&str; 25] = [
    "Noto Sans",
    "Noto Sans CJK SC",
    "Noto Sans CJK JP",
    "Noto Sans CJK KR",
    "Noto Sans CJK TC",
    "Noto Sans Devanagari",
    "Noto Sans Bengali",
    "Noto Sans Tamil",
    "Noto Sans Thai",
    "Noto Sans Symbols",
    "Noto Sans Symbols 2",
    "DejaVu Sans",
    "PingFang SC",
    "Hiragino Sans",
    "Apple SD Gothic Neo",
    "Kohinoor Devanagari",
    "Thonburi",
    "Apple Symbols",
    "Microsoft YaHei",
    "Yu Gothic",
    "Malgun Gothic",
    "Nirmala UI",
    "Leelawadee UI",
    "Segoe UI Symbol",
    "Arial Unicode MS",
];

/// Installed emoji families, tried before the others for an emoji.
const EMOJI_FALLBACK_FAMILIES: [&str; 6] = [
    "Apple Color Emoji",
    "Segoe UI Emoji",
    "Noto Color Emoji",
    "Twemoji Mozilla",
    "EmojiOne Color",
    "Symbola",
];

fn is_emoji(r: char) -> bool {
    matches!(
        u32::from(r),
        0x1F300..=0x1FAFF | 0x1F000..=0x1F2FF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0xFE00..=0xFE0F
            | 0x203C | 0x2049 | 0x20E3 | 0x2122 | 0x2139
    )
}

/// The script of a character that a bundled fallback face has.
fn fallback_script_of(r: char) -> Option<&'static str> {
    match u32::from(r) {
        0x0590..=0x05FF | 0xFB1D..=0xFB4F => Some("hebrew"),
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => {
            Some("arabic")
        }
        // Greek, then Cyrillic.
        0x0370..=0x04FF => Some("greek-cyrillic"),
        _ => None,
    }
}

fn has_glyph(face: &Face, r: char) -> bool {
    face.gid(u32::from(r)).is_some_and(|gid| gid != 0)
}

fn split_family_list(family: &str) -> impl Iterator<Item = &str> {
    family.split(',').map(str::trim).filter(|p| !p.is_empty())
}

/// The rules of a family, the best match for the style first; rules with
/// the same score keep their order.
fn best_first(entries: &[FontFace], style: Style) -> Vec<&FontFace> {
    let score = |ff: &FontFace| {
        let bold = matches!(ff.weight.as_str(), "bold" | "700");
        let italic = matches!(ff.style.as_str(), "italic" | "oblique");
        2 * i32::from(bold == style.bold) + i32::from(italic == style.italic)
    };
    let mut out: Vec<&FontFace> = entries.iter().collect();
    out.sort_by_key(|ff| -score(ff));
    out
}

impl Default for FaceCache {
    fn default() -> Self {
        FaceCache::new()
    }
}

impl FaceCache {
    /// A cache with the bundled substitutes only.
    pub fn new() -> FaceCache {
        FaceCache::with_fonts(&[], None, None)
    }

    /// A cache with `@font-face` rules, a loader for their `url()` sources,
    /// and a font provider for their `local()` sources and for family
    /// names.
    pub fn with_fonts(
        faces: &[FontFace],
        loader: Option<Arc<dyn ResourceLoader>>,
        sys: Option<Arc<dyn SystemFontProvider>>,
    ) -> FaceCache {
        let mut font_faces: HashMap<String, Vec<FontFace>> = HashMap::new();
        for ff in faces {
            font_faces
                .entry(normalize_family(&ff.family))
                .or_default()
                .push(ff.clone());
        }
        FaceCache {
            state: Mutex::new(State {
                provider_budget: DEFAULT_PROVIDER_BUDGET,
                ..State::default()
            }),
            font_faces,
            loader,
            sys,
        }
    }

    fn log(&self, message: impl FnOnce() -> String) {
        tracing::warn!("{}", message());
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The face for a `font-family` list and a style: the first family of
    /// the list that gives a face; if none does, the bundled serif (with a
    /// log message). `None` only if the bundled fonts cannot be read.
    pub fn resolve(&self, family: &str, style: Style) -> Option<Arc<Face>> {
        let key = (normalize_family(family), style);
        let mut state = self.lock();
        if let Some(entry) = state.faces.get(&key) {
            return entry.clone();
        }
        let face = self.resolve_list(&mut state, family, style);
        state.faces.insert(key, face.clone());
        face
    }

    /// Sets a directory of font files that are tried for a character that
    /// no face of the family list and no bundled face has.
    pub fn set_fallback_dir(&self, dir: impl Into<PathBuf>) {
        let mut state = self.lock();
        state.fallback_dir = Some(dir.into());
        state.dir_faces = None;
        state.fallbacks.clear();
    }

    /// Sets the most bytes of font files that the faces from the font
    /// provider (the installed fonts) may hold together. A file that does
    /// not fit is skipped with a log line, and the lookup goes on to the
    /// next family, as for a family that is not installed. A file that
    /// was loaded stays. The default is [`DEFAULT_PROVIDER_BUDGET`].
    pub fn set_provider_budget(&self, bytes: usize) {
        self.lock().provider_budget = bytes;
    }

    /// A face that has a glyph for the character `r`, for text whose own
    /// face does not have it. The order is: each family of the list, the
    /// bundled face of the script, the fallback directory, and installed
    /// families (emoji families first for an emoji).
    pub fn resolve_fallback(&self, r: char, family: &str, style: Style) -> Option<Arc<Face>> {
        let key = (r, normalize_family(family), style);
        let mut state = self.lock();
        if let Some(entry) = state.fallbacks.get(&key) {
            return entry.clone();
        }
        let face = self.find_fallback(&mut state, r, family, style);
        state.fallbacks.insert(key, face.clone());
        face
    }

    fn find_fallback(
        &self,
        state: &mut State,
        r: char,
        family: &str,
        style: Style,
    ) -> Option<Arc<Face>> {
        let with_glyph = |face: Option<Arc<Face>>| face.filter(|f| has_glyph(f, r));
        for name in split_family_list(family) {
            let key = format!("\0single:{}", normalize_family(name));
            let face = self.cached(state, key, style, |state| {
                self.resolve_font_face(name, style)
                    .or_else(|| self.resolve_provider(state, name, style))
                    .or_else(|| Face::load_standard(name, style).map(Arc::new))
            });
            if let Some(face) = with_glyph(face) {
                return Some(face);
            }
        }
        if let Some(script) = fallback_script_of(r) {
            let face = self.cached(state, format!("\0fallback:{script}"), style, |_| {
                Face::load_script_fallback(u32::from(r), style).map(Arc::new)
            });
            if let Some(face) = with_glyph(face) {
                return Some(face);
            }
        }
        if let Some(face) = self
            .dir_fallback_faces(state)
            .iter()
            .find(|f| has_glyph(f, r))
        {
            return Some(face.clone());
        }
        let emoji: &[&str] = if is_emoji(r) {
            &EMOJI_FALLBACK_FAMILIES
        } else {
            &[]
        };
        for name in emoji.iter().chain(&SYSTEM_FALLBACK_FAMILIES) {
            let key = format!("\0installed:{}", normalize_family(name));
            let face = self.cached(state, key, style, |state| {
                self.resolve_provider(state, name, style)
            });
            if let Some(face) = with_glyph(face) {
                return Some(face);
            }
        }
        None
    }

    /// An internal lookup with its answer kept.
    fn cached(
        &self,
        state: &mut State,
        key: String,
        style: Style,
        load: impl FnOnce(&mut State) -> Entry,
    ) -> Entry {
        let key = (key, style);
        if let Some(entry) = state.faces.get(&key) {
            return entry.clone();
        }
        let entry = load(state);
        state.faces.insert(key, entry.clone());
        entry
    }

    /// The faces of the fallback directory. The directory is read one time;
    /// a file that is not a font is skipped with a log message.
    fn dir_fallback_faces<'s>(&self, state: &'s mut State) -> &'s [Arc<Face>] {
        let dir = state.fallback_dir.clone();
        state.dir_faces.get_or_insert_with(|| {
            let Some(dir) = dir else { return Vec::new() };
            let shown = dir.display();
            let entries = match std::fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(e) => {
                    self.log(|| format!("font: fallback directory {shown:?}: {e}"));
                    return Vec::new();
                }
            };
            // In name order, so that the order does not depend on the file
            // system.
            let mut names: Vec<String> = entries
                .filter_map(|e| e.ok())
                .filter(|e| !e.path().is_dir())
                .filter_map(|e| e.file_name().into_string().ok())
                .collect();
            names.sort();
            let mut faces = Vec::new();
            for name in names {
                let ext = extension(&name);
                if matches!(ext.as_str(), ".ttc" | ".otc") {
                    self.log(|| {
                        format!("font: fallback directory {shown:?}: {name}: skipped, font collections are not supported")
                    });
                    continue;
                }
                if !FONT_EXTS.contains(&ext.as_str()) {
                    continue;
                }
                let data = match std::fs::read(dir.join(&name)) {
                    Ok(data) => data,
                    Err(e) => {
                        self.log(|| format!("font: fallback directory {shown:?}: {name}: {e}"));
                        continue;
                    }
                };
                match Face::load_sfnt_vec(data) {
                    Ok(face) => faces.push(Arc::new(face)),
                    Err(e) => self.log(|| {
                        format!(
                            "font: fallback directory {shown:?}: {name}: {}",
                            ErrorChain(&e)
                        )
                    }),
                }
            }
            faces
        })
    }

    fn resolve_list(&self, state: &mut State, family: &str, style: Style) -> Option<Arc<Face>> {
        for name in split_family_list(family) {
            let face = self
                .resolve_font_face(name, style)
                .or_else(|| self.resolve_provider(state, name, style))
                .or_else(|| Face::load_standard(name, style).map(Arc::new));
            if face.is_some() {
                return face;
            }
        }
        // No family gives a face: text must still render.
        let face = Face::load_standard(DEFAULT_FALLBACK_FAMILY, style)?;
        self.log(|| {
            format!("font: no face for {family:?}; substituting bundled {DEFAULT_FALLBACK_FAMILY}")
        });
        Some(Arc::new(face))
    }

    /// A face from the font provider, by family and style. A file that an
    /// earlier lookup loaded gives the face of that lookup.
    fn resolve_provider(&self, state: &mut State, family: &str, style: Style) -> Option<Arc<Face>> {
        let sys = self.sys.as_ref()?;
        let provider = sys.as_provider()?;
        let id = match sys.locate(family, style.bold, style.italic) {
            Located::Missing => return None,
            // The file is known before it is read: a file that a lookup
            // loaded, skipped or could not use is not read again.
            Located::Found(id) => {
                if let Some(face) = state.located.get(&id) {
                    return Some(face.clone());
                }
                if state.unusable.contains(&id) {
                    return None;
                }
                let size = usize::try_from(id.len).unwrap_or(usize::MAX);
                if !self.fits(state, family, size) {
                    state.unusable.insert(id);
                    return None;
                }
                Some(id)
            }
            Located::Unknown => None,
        };
        let Some(raw) = provider.load_styled(family, style.bold, style.italic) else {
            if let Some(id) = id {
                state.unusable.insert(id);
            }
            return None;
        };
        if let Some(face) = state
            .provider_faces
            .iter()
            .find(|f| f.program_bytes().0 == raw.as_slice())
        {
            let face = face.clone();
            if let Some(id) = id {
                state.located.insert(id, face.clone());
            }
            return Some(face);
        }
        let size = raw.len();
        if id.is_none() {
            // A file that the provider cannot locate is known by its
            // content, so that a skip is logged one time for it too.
            let key = (size, content_hash(&raw));
            if state.skipped_content.contains(&key) {
                return None;
            }
            if !self.fits(state, family, size) {
                state.skipped_content.insert(key);
                return None;
            }
        }
        match Face::load_sfnt_vec(raw) {
            Ok(face) => {
                let face = Arc::new(face);
                state.provider_bytes = state.provider_bytes.saturating_add(size);
                state.provider_faces.push(face.clone());
                if let Some(id) = id {
                    state.located.insert(id, face.clone());
                }
                Some(face)
            }
            Err(e) => {
                if let Some(id) = id {
                    state.unusable.insert(id);
                }
                self.log(|| {
                    format!(
                        "font provider {family:?}: decode failed (non-sfnt program?): {}",
                        ErrorChain(&e)
                    )
                });
                None
            }
        }
    }

    /// Reports whether `size` more bytes of provider files fit the budget,
    /// with a log line if not.
    fn fits(&self, state: &State, family: &str, size: usize) -> bool {
        let (used, budget) = (state.provider_bytes, state.provider_budget);
        if used.checked_add(size).is_some_and(|n| n <= budget) {
            return true;
        }
        self.log(|| {
            format!(
                "font provider {family:?}: skipped, its {size} bytes pass the budget of \
                 {budget} bytes for installed fonts ({used} used)"
            )
        });
        false
    }

    /// A face from the `@font-face` rules of a family: the first source,
    /// of the best rule first, that loads and decodes.
    fn resolve_font_face(&self, family: &str, style: Style) -> Option<Arc<Face>> {
        let entries = self.font_faces.get(&normalize_family(family))?;
        for ff in best_first(entries, style) {
            for src in &ff.sources {
                let raw = if !src.local.is_empty() {
                    self.sys.as_ref().and_then(|sys| sys.load_local(&src.local))
                } else if !src.url.is_empty() {
                    self.loader
                        .as_ref()
                        .and_then(|loader| match loader.load(&src.url) {
                            Ok(resource) => Some(resource.data),
                            Err(e) => {
                                self.log(|| {
                                    format!(
                                        "@font-face {family:?}: fetch {:?} failed: {}",
                                        src.url,
                                        ErrorChain(&e)
                                    )
                                });
                                None
                            }
                        })
                } else {
                    None
                };
                let Some(raw) = raw else { continue };
                match Face::load_sfnt_vec(raw) {
                    Ok(face) => return Some(Arc::new(face)),
                    Err(e) => self.log(|| {
                        format!("@font-face {family:?}: decode failed: {}", ErrorChain(&e))
                    }),
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DiskFontProvider;
    use omnidoc_css::FontSource;
    use omnidoc_font::Provider;
    use omnidoc_resource::{LoadError, MapLoader, Resource};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const REGULAR: Style = Style {
        bold: false,
        italic: false,
    };
    const BOLD: Style = Style {
        bold: true,
        italic: false,
    };

    fn fonts_dir() -> PathBuf {
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata"))
    }

    fn webfont() -> Vec<u8> {
        std::fs::read(fonts_dir().join("webfont.ttf")).unwrap()
    }

    /// A loader that keeps the references that were requested.
    #[derive(Default)]
    struct Recording {
        inner: MapLoader,
        refs: Mutex<Vec<String>>,
    }

    impl ResourceLoader for Recording {
        fn load(&self, reference: &str) -> Result<Resource, LoadError> {
            self.refs.lock().unwrap().push(reference.to_string());
            self.inner.load(reference)
        }
    }

    fn loader(files: &[&str]) -> Arc<Recording> {
        let mut inner = MapLoader::default();
        for f in files {
            inner.0.insert(
                f.to_string(),
                Resource {
                    data: webfont(),
                    content_type: String::new(),
                },
            );
        }
        Arc::new(Recording {
            inner,
            refs: Mutex::default(),
        })
    }

    fn rule(family: &str, weight: &str, sources: &[(&str, &str)]) -> FontFace {
        FontFace {
            family: family.into(),
            weight: weight.into(),
            style: String::new(),
            sources: sources
                .iter()
                .map(|(local, url)| FontSource {
                    local: local.to_string(),
                    url: url.to_string(),
                    format: String::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn downloaded_face_is_cached() {
        let l = loader(&["my.ttf"]);
        let c = FaceCache::with_fonts(
            &[rule("My Face", "", &[("", "my.ttf")])],
            Some(l.clone()),
            None,
        );
        let face = c.resolve("My Face", REGULAR).unwrap();
        for name in ["My Face", "my face", "  My Face  "] {
            assert!(Arc::ptr_eq(&face, &c.resolve(name, REGULAR).unwrap()));
        }
        assert_eq!(l.refs.lock().unwrap().len(), 1);
        // The rule has no bold variant: the face is used for bold too.
        assert!(c.resolve("My Face", BOLD).is_some());
    }

    #[test]
    fn bundled_and_terminal_fallback() {
        let c = FaceCache::with_fonts(&[], None, None);
        let logs = omnidoc_testlog::lines(|| {
            assert!(c.resolve("Arial", REGULAR).is_some());
            assert!(c
                .resolve("TeX Gyre Termes, Nonesuch, serif", REGULAR)
                .is_some());
        });
        assert!(logs.is_empty());
        let serif = c.resolve("serif", REGULAR).unwrap();
        let mut last = None;
        let messages = omnidoc_testlog::lines(|| {
            for _ in 0..3 {
                last = c.resolve("Nonesuch One, Nonesuch Two", REGULAR);
            }
        });
        let face = last.unwrap();
        assert!(face.glyph(u32::from('A')).is_some());
        assert_eq!(face.program_bytes().0, serif.program_bytes().0);
        // One message for the three lookups: the answer is kept.
        assert_eq!(messages.len(), 1);
        assert!(messages[0].contains("Nonesuch One"));
        let bold = c.resolve("Nonesuch One, Nonesuch Two", BOLD).unwrap();
        assert_ne!(bold.program_bytes().0, face.program_bytes().0);
    }

    #[test]
    fn font_face_sources() {
        let l = loader(&[]);
        let c = FaceCache::with_fonts(
            &[rule("Arial", "", &[("", "missing.ttf")])],
            Some(l.clone()),
            None,
        );
        assert!(c.resolve("Arial", REGULAR).is_some() && c.resolve("Arial", REGULAR).is_some());
        assert_eq!(l.refs.lock().unwrap().len(), 1);

        let disk: Arc<dyn SystemFontProvider> = Arc::new(DiskFontProvider { dir: fonts_dir() });
        let c = FaceCache::with_fonts(
            &[rule("Local Face", "", &[("webfont", "")])],
            None,
            Some(disk),
        );
        assert!(c.resolve("Local Face", REGULAR).unwrap().is_open_type());

        // With no provider a `local()` source is skipped.
        let l = loader(&["u.ttf"]);
        let c = FaceCache::with_fonts(
            &[rule("X", "", &[("nope", ""), ("", "u.ttf")])],
            Some(l),
            None,
        );
        assert!(c.resolve("X", REGULAR).unwrap().is_open_type());

        let l = loader(&["reg.ttf", "bold.ttf"]);
        let rules = [
            rule("Two", "", &[("", "reg.ttf")]),
            rule("Two", "bold", &[("", "bold.ttf")]),
        ];
        let c = FaceCache::with_fonts(&rules, Some(l.clone()), None);
        c.resolve("Two", BOLD).unwrap();
        c.resolve("Two", REGULAR).unwrap();
        assert_eq!(*l.refs.lock().unwrap(), ["bold.ttf", "reg.ttf"]);
    }

    /// A provider that has one family, and counts its lookups.
    struct Stub {
        family: &'static str,
        data: Vec<u8>,
        calls: AtomicUsize,
    }

    impl Provider for Stub {
        fn load_styled(&self, family: &str, _: bool, _: bool) -> Option<Vec<u8>> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            (family == self.family).then(|| self.data.clone())
        }
    }

    impl SystemFontProvider for Stub {
        fn load_local(&self, _: &str) -> Option<Vec<u8>> {
            None
        }
        fn as_provider(&self) -> Option<&dyn Provider> {
            Some(self)
        }
    }

    // An installed family with one file gives the same bytes for each
    // style. The cache keeps one face for them: an emoji font is hundreds of
    // megabytes, and bold, italic and plain emoji in one document must not
    // keep a copy for each style.
    #[test]
    fn one_face_for_the_same_file_in_each_style() {
        let emoji = std::fs::read(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../testdata/gen/fonts/NotoColorEmoji-CBDT.ttf"),
        )
        .unwrap();
        let face = Face::load_sfnt(&emoji).unwrap();
        let r = ('\u{1F300}'..='\u{1FAFF}')
            .find(|&r| has_glyph(&face, r))
            .unwrap();
        let stub = Arc::new(Stub {
            family: "Noto Color Emoji",
            data: emoji,
            calls: AtomicUsize::new(0),
        });
        let c = FaceCache::with_fonts(&[], None, Some(stub));
        let styles = [
            REGULAR,
            BOLD,
            Style {
                bold: false,
                italic: true,
            },
            Style {
                bold: true,
                italic: true,
            },
        ];
        let first = c.resolve_fallback(r, "Nonesuch", REGULAR).unwrap();
        for style in styles {
            let fallback = c.resolve_fallback(r, "Nonesuch", style).unwrap();
            let named = c.resolve("Noto Color Emoji", style).unwrap();
            assert!(Arc::ptr_eq(&first, &fallback), "fallback {style:?}");
            assert!(Arc::ptr_eq(&first, &named), "family {style:?}");
        }
    }

    /// A provider of one family whose file it can locate, and that counts
    /// its reads.
    struct Locating {
        family: &'static str,
        data: Vec<u8>,
        reads: AtomicUsize,
    }

    impl Provider for Locating {
        fn load_styled(&self, family: &str, _: bool, _: bool) -> Option<Vec<u8>> {
            (family == self.family).then(|| {
                self.reads.fetch_add(1, Ordering::Relaxed);
                self.data.clone()
            })
        }
    }

    impl SystemFontProvider for Locating {
        fn load_local(&self, _: &str) -> Option<Vec<u8>> {
            None
        }
        fn as_provider(&self) -> Option<&dyn Provider> {
            Some(self)
        }
        fn locate(&self, family: &str, _: bool, _: bool) -> crate::Located {
            if family != self.family {
                return crate::Located::Missing;
            }
            crate::Located::Found(crate::FontId {
                path: PathBuf::from("/fonts/emoji.ttf"),
                index: 0,
                len: self.data.len() as u64,
            })
        }
    }

    const STYLES: [Style; 4] = [
        REGULAR,
        BOLD,
        Style {
            bold: false,
            italic: true,
        },
        Style {
            bold: true,
            italic: true,
        },
    ];

    // A provider that locates its file is read one time for each file:
    // lookups by name and as a fallback, in each style, share the read.
    // An emoji file is about 200 MB, so each read costs that much memory
    // for a time.
    #[test]
    fn a_located_file_is_read_once() {
        let emoji = std::fs::read(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../testdata/gen/fonts/NotoColorEmoji-CBDT.ttf"),
        )
        .unwrap();
        let face = Face::load_sfnt(&emoji).unwrap();
        let r = ('\u{1F300}'..='\u{1FAFF}')
            .find(|&r| has_glyph(&face, r))
            .unwrap();
        let p = Arc::new(Locating {
            family: "Noto Color Emoji",
            data: emoji,
            reads: AtomicUsize::new(0),
        });
        let c = FaceCache::with_fonts(&[], None, Some(p.clone()));
        for style in STYLES {
            assert!(c.resolve_fallback(r, "Nonesuch", style).is_some());
            assert!(c.resolve("Noto Color Emoji", style).is_some());
        }
        assert_eq!(p.reads.load(Ordering::Relaxed), 1);

        // A file over the budget is not read, and is logged one time.
        let c = FaceCache::with_fonts(&[], None, Some(p.clone()));
        c.set_provider_budget(1000);
        p.reads.store(0, Ordering::Relaxed);
        let logs = omnidoc_testlog::lines(|| {
            for style in STYLES {
                assert!(c.resolve_fallback(r, "Nonesuch", style).is_none());
            }
        });
        assert_eq!(p.reads.load(Ordering::Relaxed), 0);
        assert_eq!(logs.len(), 1, "{logs:?}");
    }

    /// A provider of some families, each one file.
    struct Families(Vec<(&'static str, Vec<u8>)>);

    impl Provider for Families {
        fn load_styled(&self, family: &str, _: bool, _: bool) -> Option<Vec<u8>> {
            self.0
                .iter()
                .find(|(f, _)| *f == family)
                .map(|(_, d)| d.clone())
        }
    }

    impl SystemFontProvider for Families {
        fn load_local(&self, _: &str) -> Option<Vec<u8>> {
            None
        }
        fn as_provider(&self) -> Option<&dyn Provider> {
            Some(self)
        }
    }

    // The installed fonts that a document may load are bounded: a
    // document that names (or falls back to) many installed families
    // must not load each font of the system. Over the budget a face is
    // skipped with a log line, and the lookup goes on to the next family.
    #[test]
    fn provider_budget() {
        let composite = std::fs::read(fonts_dir().join("composite.ttf")).unwrap();
        let (web, comp) = (
            Face::load_sfnt(&webfont()).unwrap(),
            Face::load_sfnt(&composite).unwrap(),
        );
        let r = (' '..='\u{FFFF}')
            .find(|&r| has_glyph(&comp, r) && !has_glyph(&web, r))
            .unwrap();
        let families = Arc::new(Families(vec![
            ("Noto Sans", webfont()),
            ("DejaVu Sans", composite),
        ]));
        // With room for both files, the second family has the character.
        let c = FaceCache::with_fonts(&[], None, Some(families.clone()));
        assert!(c.resolve_fallback(r, "Nonesuch", REGULAR).is_some());

        let c = FaceCache::with_fonts(&[], None, Some(families));
        c.set_provider_budget(webfont().len());
        let logs = omnidoc_testlog::lines(|| {
            assert!(c.resolve_fallback(r, "Nonesuch", REGULAR).is_none());
        });
        assert_eq!(logs.len(), 1, "{logs:?}");
        assert!(
            logs[0].contains("DejaVu Sans") && logs[0].contains("budget"),
            "{logs:?}"
        );
        // A face that is loaded costs nothing more for a second lookup.
        assert!(c.resolve("Noto Sans", BOLD).unwrap().is_open_type());
    }

    #[test]
    fn provider() {
        let stub = Arc::new(Stub {
            family: "Arial",
            data: webfont(),
            calls: AtomicUsize::new(0),
        });
        let c = FaceCache::with_fonts(&[], None, Some(stub.clone()));
        // The bundled Arial substitute is a Type 1 face; the provider face is not.
        assert!(c.resolve("Arial", REGULAR).unwrap().is_open_type());
        assert_eq!(stub.calls.load(Ordering::Relaxed), 1);
        let bad = Arc::new(Stub {
            family: "Arial",
            data: b"not a font".to_vec(),
            calls: AtomicUsize::new(0),
        });
        let c = FaceCache::with_fonts(&[], None, Some(bad));
        assert!(!c.resolve("Arial", REGULAR).unwrap().is_open_type());
    }

    #[test]
    fn fallback_for_a_character() {
        let c = FaceCache::new();
        // A bundled face of the script.
        let hebrew = c.resolve_fallback('\u{5D0}', "Arial", REGULAR).unwrap();
        assert!(has_glyph(&hebrew, '\u{5D0}'));
        assert!(Arc::ptr_eq(
            &hebrew,
            &c.resolve_fallback('\u{5D0}', "Arial", REGULAR).unwrap()
        ));
        // A later family of the list.
        let latin = c.resolve_fallback('A', "Nonesuch, Arial", REGULAR).unwrap();
        assert!(has_glyph(&latin, 'A'));
        // No bundled face has the character, and there is no provider.
        assert!(c.resolve_fallback('\u{4E2D}', "Arial", REGULAR).is_none());
        assert!(c.resolve_fallback('\u{1F600}', "Arial", REGULAR).is_none());

        // An installed family, last.
        let stub = Arc::new(Stub {
            family: "Noto Sans",
            data: webfont(),
            calls: AtomicUsize::new(0),
        });
        let c = FaceCache::with_fonts(&[], None, Some(stub));
        let glyph = "webfont"
            .chars()
            .find(|&r| has_glyph(&Face::load_sfnt(&webfont()).unwrap(), r));
        assert!(glyph.is_some_and(|r| c.resolve_fallback(r, "Nonesuch", REGULAR).is_some()));
        assert!(is_emoji('\u{1F600}') && is_emoji('\u{2122}') && !is_emoji('A'));
        assert_eq!(
            (fallback_script_of('\u{627}'), fallback_script_of('A')),
            (Some("arabic"), None)
        );
    }

    #[test]
    fn fallback_directory() {
        let dir =
            std::env::temp_dir().join(format!("omnidoc-layout-font-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("z-good.ttf"), webfont()).unwrap();
        std::fs::write(dir.join("a-broken.ttf"), "not a font").unwrap();
        std::fs::write(dir.join("notes.txt"), "text").unwrap();
        std::fs::write(dir.join("many.ttc"), "ttcf").unwrap();
        let c = FaceCache::with_fonts(&[], None, None);
        // A character that the web font has and the bundled Greek face does
        // not: a private use character is in no bundled face.
        let web = Face::load_sfnt(&webfont()).unwrap();
        let r = ('A'..='z').find(|&r| has_glyph(&web, r)).unwrap();
        let logs = omnidoc_testlog::lines(|| {
            assert!(c.resolve_fallback(r, "Nonesuch", REGULAR).is_none());
            c.set_fallback_dir(&dir);
            assert!(c
                .resolve_fallback(r, "Nonesuch", REGULAR)
                .unwrap()
                .is_open_type());
        });
        assert_eq!(logs.len(), 2, "{logs:?}");
        assert!(
            logs[0].contains("a-broken.ttf") && logs[1].contains("collections are not supported")
        );
        c.set_fallback_dir(dir.join("missing"));
        assert!(c.resolve_fallback(r, "Nonesuch", REGULAR).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
