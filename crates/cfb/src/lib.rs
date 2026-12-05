//! A reader of Compound File Binary (CFB, OLE2) containers, as in legacy
//! Office files. Port of Go `pkg/internal/cfb`.

use std::collections::HashSet;

use omnidoc_gostd::quote;

/// The first 8 bytes of a compound file.
pub const SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// The largest stream that `read_stream` reads.
pub const MAX_STREAM_SIZE: u64 = 256 << 20;

const MAX_REG_SECT: u32 = 0xFFFF_FFFA;
const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
const FREE_SECT: u32 = 0xFFFF_FFFF;
const NO_STREAM: u32 = 0xFFFF_FFFF;
const HEADER_SIZE: usize = 512;
const DIR_ENTRY_SIZE: usize = 128;
const HEADER_DIFAT_LEN: usize = 109;
const TYPE_STORAGE: u8 = 1;
const TYPE_STREAM: u8 = 2;
const TYPE_ROOT: u8 = 5;

/// The errors of Go `cfb` (`ErrNotCFB`, `ErrCorrupt`, `ErrNotFound`). The
/// text is the Go error text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NotCfb,
    Corrupt(String),
    NotFound(String),
}

impl Error {
    /// Go `fmt.Errorf("<what>: %w", err)`.
    fn within(self, what: &str) -> Error {
        match self {
            Error::Corrupt(m) => Error::Corrupt(format!("{what}: {m}")),
            Error::NotFound(m) => not_found(format!("{what}: {m}")),
            Error::NotCfb => Error::NotCfb,
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotCfb => write!(f, "cfb: not a compound file"),
            Error::Corrupt(m) | Error::NotFound(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Default)]
struct DirEntry {
    name: String,
    typ: u8,
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: u64,
    present: bool,
}

/// An entry of a storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_storage: bool,
    /// The size of a stream; 0 for a storage.
    pub size: i64,
}

/// An open compound file.
pub struct File<'a> {
    data: &'a [u8],
    sector_size: usize,
    mini_size: usize,
    mini_cutoff: u64,
    num_sectors: u32,
    fat: Vec<u32>,
    mini_fat: Vec<u32>,
    dir: Vec<DirEntry>,
    mini_stream: Vec<u8>,
    major_version: u16,
}

pub fn is_cfb(data: &[u8]) -> bool {
    data.starts_with(&SIGNATURE)
}

fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn corrupt(what: String) -> Error {
    Error::Corrupt(format!("cfb: corrupt compound file: {what}"))
}

fn not_found(what: String) -> Error {
    Error::NotFound(format!("cfb: entry not found: {what}"))
}

/// The sectors of a chain from `start`.
fn chain(table: &[u32], start: u32, limit: u32, what: &str) -> Result<Vec<u32>, Error> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut s = start;
    while s != END_OF_CHAIN {
        if s > MAX_REG_SECT || s >= limit || s as usize >= table.len() {
            return Err(corrupt(format!(
                "{what} chain names sector {s:#x} (limit {limit})"
            )));
        }
        if !seen.insert(s) {
            return Err(corrupt(format!("{what} chain cycles at sector {s}")));
        }
        out.push(s);
        s = table[s as usize];
    }
    Ok(out)
}

impl<'a> File<'a> {
    pub fn open(data: &'a [u8]) -> Result<File<'a>, Error> {
        if !is_cfb(data) || data.len() < HEADER_SIZE {
            return Err(Error::NotCfb);
        }
        let major_version = le16(data, 26);
        let bom = le16(data, 28);
        if bom != 0xFFFE {
            return Err(corrupt(format!("byte order mark {bom:#x}")));
        }
        let shift = le16(data, 30);
        if shift != 9 && shift != 12 {
            return Err(corrupt(format!("sector shift {shift}")));
        }
        let sector_size = 1usize << shift;
        let mini_shift = le16(data, 32);
        if mini_shift != 6 {
            return Err(corrupt(format!("mini sector shift {mini_shift}")));
        }
        let mini_cutoff = u64::from(le32(data, 56));
        if mini_cutoff != 4096 {
            return Err(corrupt(format!("mini stream cutoff {mini_cutoff}")));
        }
        if data.len() <= sector_size {
            return Err(corrupt("no sectors after the header".into()));
        }
        let body = data.len() - sector_size;
        let num_sectors = (body.div_ceil(sector_size) as u64).min(u64::from(MAX_REG_SECT)) as u32;
        let mut f = File {
            data,
            sector_size,
            mini_size: 1 << mini_shift,
            mini_cutoff,
            num_sectors,
            fat: Vec::new(),
            mini_fat: Vec::new(),
            dir: Vec::new(),
            mini_stream: Vec::new(),
            major_version,
        };
        f.read_fat()?;
        f.read_directory(le32(data, 48))?;
        f.read_mini(le32(data, 60))?;
        Ok(f)
    }

    fn sector(&self, n: u32) -> Result<&'a [u8], Error> {
        if n >= self.num_sectors {
            return Err(corrupt(format!(
                "sector {n} out of range ({} sectors)",
                self.num_sectors
            )));
        }
        let off = (n as usize + 1) * self.sector_size;
        let end = (off + self.sector_size).min(self.data.len());
        Ok(&self.data[off..end])
    }

    fn read_fat(&mut self) -> Result<(), Error> {
        let data = self.data;
        let num_fat = le32(data, 44);
        if num_fat > self.num_sectors {
            return Err(corrupt(format!(
                "{num_fat} FAT sectors in a {}-sector file",
                self.num_sectors
            )));
        }
        let mut fat_sectors: Vec<u32> = Vec::with_capacity(num_fat as usize);
        let add = |s: u32, fat_sectors: &mut Vec<u32>| {
            if s <= MAX_REG_SECT && (fat_sectors.len() as u32) < num_fat {
                fat_sectors.push(s);
            }
        };
        for i in 0..HEADER_DIFAT_LEN {
            add(le32(data, 76 + 4 * i), &mut fat_sectors);
        }
        let mut next = le32(data, 68);
        let mut seen = HashSet::new();
        let per_difat = self.sector_size / 4 - 1;
        let mut walked: u32 = 0;
        while next <= MAX_REG_SECT && (fat_sectors.len() as u32) < num_fat {
            if walked > self.num_sectors {
                break;
            }
            walked += 1;
            if !seen.insert(next) {
                return Err(corrupt(format!("DIFAT chain cycles at sector {next}")));
            }
            let sec = self.sector(next).map_err(|e| e.within("DIFAT"))?;
            if sec.len() < self.sector_size {
                return Err(corrupt(format!("DIFAT sector {next} truncated")));
            }
            for i in 0..per_difat {
                add(le32(sec, 4 * i), &mut fat_sectors);
            }
            next = le32(sec, 4 * per_difat);
        }
        if (fat_sectors.len() as u32) < num_fat {
            return Err(corrupt(format!(
                "found {} of {num_fat} FAT sectors",
                fat_sectors.len()
            )));
        }
        let mut fat = Vec::with_capacity(fat_sectors.len() * (self.sector_size / 4));
        for s in fat_sectors {
            let sec = self.sector(s).map_err(|e| e.within("FAT"))?;
            fat.extend(sec.chunks_exact(4).map(|c| le32(c, 0)));
        }
        self.fat = fat;
        Ok(())
    }

    fn read_chain(&self, start: u32, what: &str) -> Result<Vec<u8>, Error> {
        let secs = chain(&self.fat, start, self.num_sectors, what)?;
        let mut buf = Vec::with_capacity(secs.len() * self.sector_size);
        for s in secs {
            buf.extend_from_slice(self.sector(s)?);
        }
        Ok(buf)
    }

    fn read_directory(&mut self, start: u32) -> Result<(), Error> {
        let raw = self.read_chain(start, "directory")?;
        let count = raw.len() / DIR_ENTRY_SIZE;
        if count == 0 {
            return Err(corrupt("empty directory".into()));
        }
        self.dir = (0..count)
            .map(|i| {
                let e = &raw[i * DIR_ENTRY_SIZE..(i + 1) * DIR_ENTRY_SIZE];
                let typ = e[66];
                if typ != TYPE_STORAGE && typ != TYPE_STREAM && typ != TYPE_ROOT {
                    return DirEntry {
                        typ,
                        ..Default::default()
                    };
                }
                let name_len = usize::from(le16(e, 64)).min(64);
                let units: Vec<u16> = (0..name_len / 2)
                    .map(|j| le16(e, 2 * j))
                    .take_while(|&u| u != 0)
                    .collect();
                let mut size = u64::from(le32(e, 120)) | u64::from(le32(e, 124)) << 32;
                if self.major_version == 3 {
                    size &= 0xFFFF_FFFF;
                }
                DirEntry {
                    name: String::from_utf16_lossy(&units),
                    typ,
                    left: le32(e, 68),
                    right: le32(e, 72),
                    child: le32(e, 76),
                    start: le32(e, 116),
                    size,
                    present: true,
                }
            })
            .collect();
        if !self.dir[0].present || self.dir[0].typ != TYPE_ROOT {
            return Err(corrupt("first directory entry is not the root".into()));
        }
        Ok(())
    }

    fn read_mini(&mut self, mini_fat_start: u32) -> Result<(), Error> {
        let (start, size) = (self.dir[0].start, self.dir[0].size);
        if start == END_OF_CHAIN || size == 0 {
            return Ok(());
        }
        if size > self.data.len() as u64 {
            return Err(corrupt(format!("mini stream size {size} exceeds the file")));
        }
        let ms = self.read_chain(start, "mini stream")?;
        if (ms.len() as u64) < size {
            return Err(corrupt(format!(
                "mini stream is {} bytes, entry says {size}",
                ms.len()
            )));
        }
        self.mini_stream = ms[..size as usize].to_vec();
        if mini_fat_start == END_OF_CHAIN || mini_fat_start == FREE_SECT {
            return Ok(());
        }
        let raw = self.read_chain(mini_fat_start, "mini FAT")?;
        self.mini_fat = raw.chunks_exact(4).map(|c| le32(c, 0)).collect();
        Ok(())
    }

    /// The entries of a storage, from its red-black tree (in the order of
    /// the Go walk).
    fn children(&self, parent: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut stack = vec![self.dir[parent as usize].child];
        while let Some(id) = stack.pop() {
            if id == NO_STREAM || id as usize >= self.dir.len() || id == 0 || !seen.insert(id) {
                continue;
            }
            let d = &self.dir[id as usize];
            if !d.present {
                continue;
            }
            out.push(id);
            stack.push(d.right);
            stack.push(d.left);
        }
        out
    }

    fn lookup(&self, path: &[&str]) -> Result<u32, Error> {
        let mut cur = 0u32;
        for (i, name) in path.iter().enumerate() {
            if self.dir[cur as usize].typ == TYPE_STREAM {
                return Err(not_found(format!(
                    "{} is a stream",
                    quote(&path[..i].join("/"))
                )));
            }
            match self
                .children(cur)
                .into_iter()
                .find(|&id| omnidoc_gostd::equal_fold(&self.dir[id as usize].name, name))
            {
                Some(id) => cur = id,
                None => return Err(not_found(quote(&path[..=i].join("/")))),
            }
        }
        Ok(cur)
    }

    pub fn has(&self, path: &[&str]) -> bool {
        self.lookup(path).is_ok()
    }

    pub fn has_stream(&self, path: &[&str]) -> bool {
        self.lookup(path)
            .is_ok_and(|id| self.dir[id as usize].typ == TYPE_STREAM)
    }

    pub fn list(&self, path: &[&str]) -> Result<Vec<Entry>, Error> {
        let id = self.lookup(path)?;
        if self.dir[id as usize].typ == TYPE_STREAM {
            return Err(not_found(format!("{} is a stream", quote(&path.join("/")))));
        }
        Ok(self
            .children(id)
            .into_iter()
            .map(|c| {
                let d = &self.dir[c as usize];
                let stream = d.typ == TYPE_STREAM;
                Entry {
                    name: d.name.clone(),
                    is_storage: !stream,
                    size: if stream { d.size as i64 } else { 0 },
                }
            })
            .collect())
    }

    pub fn read_stream(&self, path: &[&str]) -> Result<Vec<u8>, Error> {
        let id = self.lookup(path)?;
        let d = &self.dir[id as usize];
        if d.typ != TYPE_STREAM {
            return Err(not_found(format!(
                "{} is a storage",
                quote(&path.join("/"))
            )));
        }
        if d.size > MAX_STREAM_SIZE {
            return Err(corrupt(format!(
                "stream {} declares {} bytes (cap {MAX_STREAM_SIZE})",
                quote(&d.name),
                d.size
            )));
        }
        if d.size == 0 {
            return Ok(Vec::new());
        }
        if d.size < self.mini_cutoff {
            return self.read_mini_stream(d);
        }
        if d.size > self.data.len() as u64 {
            return Err(corrupt(format!(
                "stream {} declares {} bytes in a {}-byte file",
                quote(&d.name),
                d.size,
                self.data.len()
            )));
        }
        let mut buf = self.read_chain(d.start, &format!("stream {}", d.name))?;
        if (buf.len() as u64) < d.size {
            return Err(corrupt(format!(
                "stream {} is {} bytes, entry says {}",
                quote(&d.name),
                buf.len(),
                d.size
            )));
        }
        buf.truncate(d.size as usize);
        Ok(buf)
    }

    fn read_mini_stream(&self, d: &DirEntry) -> Result<Vec<u8>, Error> {
        let limit = self.mini_stream.len().div_ceil(self.mini_size) as u32;
        let secs = chain(
            &self.mini_fat,
            d.start,
            limit,
            &format!("mini stream {}", d.name),
        )?;
        let mut buf = Vec::with_capacity(secs.len() * self.mini_size);
        for s in secs {
            let off = s as usize * self.mini_size;
            let end = (off + self.mini_size).min(self.mini_stream.len());
            buf.extend_from_slice(&self.mini_stream[off..end]);
        }
        if (buf.len() as u64) < d.size {
            return Err(corrupt(format!(
                "stream {} is {} bytes, entry says {}",
                quote(&d.name),
                buf.len(),
                d.size
            )));
        }
        buf.truncate(d.size as usize);
        Ok(buf)
    }
}
