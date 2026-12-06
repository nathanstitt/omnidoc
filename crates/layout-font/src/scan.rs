//! The list of system fonts. `fontdb::Database::load_system_fonts` reads
//! each font file whole to describe its faces; with the fonts of a desktop
//! that is hundreds of MB for each list. This scan walks the same
//! directories in the same order, but reads only the table directory and
//! the `name`, `OS/2` and `post` tables of each face, the tables that
//! `fontdb` reads. `fontdb` then parses a small copy of the face, so the
//! list and the font matching do not change. The list is made one time
//! for each process.

use std::collections::HashSet;
use std::fs::{DirEntry, File, FileType};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The tables that `fontdb` reads to describe a face.
const TABLES: [&[u8; 4]; 3] = [b"name", b"OS/2", b"post"];

/// The faces of a collection that are read; a damaged count can not make
/// a large allocation.
const MAX_FACES: u32 = 4096;

/// A table larger than this is read as absent.
const MAX_TABLE_BYTES: u32 = 16 << 20;

/// The magic numbers that `ttf_parser` accepts for a face.
const FACE_MAGICS: [&[u8; 4]; 3] = [b"\0\x01\0\0", b"true", b"OTTO"];

/// The system font list, made at the first call.
pub(crate) fn system_fonts() -> &'static fontdb::Database {
    static DB: OnceLock<fontdb::Database> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = fontdb::Database::new();
        // One set of seen paths for all the directories, as in `fontdb`.
        let mut walk = Walk {
            db: &mut db,
            seen: HashSet::new(),
        };
        for dir in system_dirs() {
            walk.dir(&dir);
        }
        db
    })
}

/// The font directories of the system, in the order of `fontdb`.
fn system_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut dirs: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "windows") {
        let root = std::env::var_os("SYSTEMROOT")
            .map_or_else(|| PathBuf::from("C:\\Windows\\"), PathBuf::from);
        dirs.push(root.join("Fonts"));
        if let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
            dirs.push(profile.join("AppData\\Local\\Microsoft\\Windows\\Fonts"));
            dirs.push(profile.join("AppData\\Roaming\\Microsoft\\Windows\\Fonts"));
        }
    } else if cfg!(target_os = "macos") {
        dirs.push("/Library/Fonts".into());
        dirs.push("/System/Library/Fonts".into());
        if let Ok(assets) = std::fs::read_dir("/System/Library/AssetsV2") {
            dirs.extend(assets.flatten().filter_map(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("com_apple_MobileAsset_Font")
                    .then(|| e.path())
            }));
        }
        dirs.push("/Network/Library/Fonts".into());
        dirs.extend(home.map(|h| h.join("Library/Fonts")));
    } else if cfg!(unix) && !cfg!(target_os = "android") {
        dirs = fontconfig_dirs(home.as_deref());
        if dirs.is_empty() {
            dirs.push("/usr/share/fonts/".into());
            dirs.push("/usr/local/share/fonts/".into());
            if let Some(h) = home {
                dirs.push(h.join(".fonts"));
                dirs.push(h.join(".local/share/fonts"));
            }
        }
    }
    dirs
}

/// The `<dir>` entries of the fontconfig configuration, read as `fontdb`
/// reads them. The configuration is not used for anything else: the
/// generic families it names are not looked up.
#[cfg(all(unix, not(any(target_os = "macos", target_os = "android"))))]
fn fontconfig_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut config = fontconfig_parser::FontConfig::default();
    if let Some(file) = std::env::var_os("FONTCONFIG_FILE") {
        let _ = config.merge_config(Path::new(&file));
    } else {
        let xdg = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home.map(|h| h.join(".config")));
        let read_global = xdg.is_none_or(|p| {
            config
                .merge_config(&p.join("fontconfig/fonts.conf"))
                .is_err()
        });
        if read_global {
            let _ = config.merge_config(Path::new("/etc/fonts/local.conf"));
        }
        let _ = config.merge_config(Path::new("/etc/fonts/fonts.conf"));
    }
    config
        .dirs
        .into_iter()
        .filter_map(|d| match d.path.strip_prefix("~") {
            Ok(rest) => home.map(|h| h.join(rest)),
            Err(_) => Some(d.path),
        })
        .collect()
}

#[cfg(not(all(unix, not(any(target_os = "macos", target_os = "android")))))]
fn fontconfig_dirs(_: Option<&Path>) -> Vec<PathBuf> {
    Vec::new()
}

/// One walk of a directory tree, with the symlink rules of `fontdb`.
struct Walk<'a> {
    db: &'a mut fontdb::Database,
    seen: HashSet<PathBuf>,
}

impl Walk<'_> {
    fn dir(&mut self, dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let Some((path, kind)) = self.canonicalize(entry.path(), &entry) else {
                continue;
            };
            if kind.is_file() {
                if let Some("ttf" | "ttc" | "TTF" | "TTC" | "otf" | "otc" | "OTF" | "OTC") =
                    path.extension().and_then(|e| e.to_str())
                {
                    self.file(&path);
                }
            } else if kind.is_dir() {
                self.dir(&path);
            }
        }
    }

    /// `fontdb`'s rule: a path is recorded once a symlinked directory was
    /// met; a symlink is followed to its canonical path, once.
    fn canonicalize(&mut self, path: PathBuf, entry: &DirEntry) -> Option<(PathBuf, FileType)> {
        let kind = entry.file_type().ok()?;
        if !kind.is_symlink() {
            if !self.seen.is_empty() {
                if self.seen.contains(&path) {
                    return None;
                }
                self.seen.insert(path.clone());
            }
            return Some((path, kind));
        }
        if self.seen.is_empty() && kind.is_dir() {
            for face in self.db.faces() {
                if let fontdb::Source::File(p) = &face.source {
                    self.seen.insert(p.clone());
                }
            }
        }
        let stat = std::fs::metadata(&path).ok()?;
        if stat.is_symlink() {
            return None;
        }
        let canon = std::fs::canonicalize(path).ok()?;
        if !self.seen.insert(canon.clone()) {
            return None;
        }
        Some((canon, stat.file_type()))
    }

    /// Adds the faces of one font file.
    fn file(&mut self, path: &Path) {
        let Ok(mut f) = File::open(path) else {
            return;
        };
        let mut head = [0u8; 12];
        if f.read_exact(&mut head).is_err() {
            return;
        }
        let offsets = if &head[..4] == b"ttcf" {
            let n = u32::from_be_bytes([head[8], head[9], head[10], head[11]]);
            let mut raw = vec![0u8; n.min(MAX_FACES) as usize * 4];
            if f.read_exact(&mut raw).is_err() {
                return;
            }
            let first = 12 + raw.len() as u64;
            raw.chunks_exact(4)
                .map(|c| u64::from(u32::from_be_bytes([c[0], c[1], c[2], c[3]])))
                // `ttf_parser` reads a face only after the offset list.
                .map(|o| (o >= first).then_some(o))
                .collect()
        } else {
            vec![Some(0)]
        };
        for (index, offset) in offsets.into_iter().enumerate() {
            let Some(face) = offset.and_then(|o| face_copy(&mut f, o)) else {
                continue;
            };
            let mut one = fontdb::Database::new();
            one.load_font_data(face);
            let info = one.faces().next().cloned();
            if let Some(mut info) = info {
                info.source = fontdb::Source::File(path.to_path_buf());
                info.index = index as u32;
                self.db.push_face_info(info);
            }
        }
    }
}

fn be_u32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

/// A copy of the face at `offset`: its header and every table record in
/// file order, with the data of the tables that `fontdb` reads. The other
/// records are kept with no data, so that a lookup by tag finds the same
/// record that it finds in the file. A table that can not be read gets a
/// range past the end of the copy, which `ttf_parser` reads as absent.
fn face_copy(f: &mut File, offset: u64) -> Option<Vec<u8>> {
    let mut head = [0u8; 12];
    f.seek(SeekFrom::Start(offset)).ok()?;
    f.read_exact(&mut head).ok()?;
    if !FACE_MAGICS.iter().any(|m| head[..4] == m[..]) {
        return None;
    }
    let n = u16::from_be_bytes([head[4], head[5]]) as usize;
    let mut records = vec![0u8; n * 16];
    f.read_exact(&mut records).ok()?;
    let mut data = Vec::new();
    let base = 12 + records.len();
    for r in records.chunks_exact_mut(16) {
        let (start, len) = (be_u32(&r[8..12]), be_u32(&r[12..16]));
        let wanted = TABLES.iter().any(|t| r[..4] == t[..]);
        let table = if wanted && len <= MAX_TABLE_BYTES {
            read_at(f, u64::from(start), len as usize)
        } else {
            None
        };
        let (start, len) = match table {
            Some(t) => {
                let at = base + data.len();
                data.extend_from_slice(&t);
                (u32::try_from(at).ok()?, len)
            }
            None if wanted => (u32::MAX, 1),
            None => (0, 0),
        };
        r[8..12].copy_from_slice(&start.to_be_bytes());
        r[12..16].copy_from_slice(&len.to_be_bytes());
    }
    let mut out = Vec::with_capacity(base + data.len());
    out.extend_from_slice(&head);
    out.extend_from_slice(&records);
    out.extend_from_slice(&data);
    Some(out)
}

fn read_at(f: &mut File, at: u64, len: usize) -> Option<Vec<u8>> {
    let mut b = vec![0u8; len];
    f.seek(SeekFrom::Start(at)).ok()?;
    f.read_exact(&mut b).ok()?;
    Some(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn faces(db: &fontdb::Database) -> Vec<String> {
        db.faces()
            .map(|f| {
                format!(
                    "{:?} {} {:?} {:?} {:?} {:?} {:?} {}",
                    f.source,
                    f.index,
                    f.families,
                    f.post_script_name,
                    f.style,
                    f.weight,
                    f.stretch,
                    f.monospaced
                )
            })
            .collect()
    }

    /// The scan gives the list that `fontdb` gives, face by face. It reads
    /// every system font whole once, so it is run by hand.
    #[test]
    #[ignore = "reads every system font; run with --ignored"]
    fn same_list_as_fontdb() {
        let mut full = fontdb::Database::new();
        full.load_system_fonts();
        let (want, got) = (faces(&full), faces(system_fonts()));
        let differ: Vec<_> = want
            .iter()
            .zip(&got)
            .filter(|(a, b)| a != b)
            .take(5)
            .collect();
        assert!(differ.is_empty(), "{differ:#?}");
        assert_eq!(want.len(), got.len());
        eprintln!("{} faces", got.len());
    }

    #[test]
    fn damaged_files_add_no_face() {
        let dir = std::env::temp_dir().join(format!("omnidoc-scan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cases: [(&str, &[u8]); 4] = [
            ("empty.ttf", b""),
            ("magic.ttf", b"abcd\0\0\0\0\0\0\0\0"),
            ("records.ttf", b"\0\x01\0\0\0\x09\0\0\0\0\0\0"),
            ("count.ttc", b"ttcf\0\x01\0\0\xff\xff\xff\xff"),
        ];
        for (name, data) in cases {
            std::fs::write(dir.join(name), data).unwrap();
        }
        let mut db = fontdb::Database::new();
        Walk {
            db: &mut db,
            seen: HashSet::new(),
        }
        .dir(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(db.len(), 0);
    }
}
