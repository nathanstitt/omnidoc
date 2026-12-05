//! The workbook globals substream and the sheet list.

use omnidoc_xlsx::{Sheet, Visibility, Workbook};

use crate::codepage::Decoder;
use crate::record::{self as rec, le16, Cursor, Record, RecordReader};
use crate::styles::{FontRec, StyleTable, XfRec};
use crate::Error;

/// BOUNDSHEET sheet kinds.
pub(crate) const SHEET_KIND_CHART: u8 = 0x02;
pub(crate) const SHEET_KIND_VBA: u8 = 0x06;

/// A BOUNDSHEET record: where the substream of a sheet starts, its name,
/// its visibility and its kind.
pub(crate) struct BoundSheet {
    pub(crate) offset: u32,
    pub(crate) state: u8,
    pub(crate) kind: u8,
    pub(crate) name: String,
}

/// The BIFF version of a stream.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Biff {
    /// BIFF8 (Excel 97–2003): Unicode strings, the 20-byte XF.
    V8,
    /// BIFF5 and BIFF7 (Excel 5.0, Excel 95): byte strings in the code
    /// page, the 16-byte XF.
    V5,
}

/// The state of one workbook parse.
pub(crate) struct WbParser<'a> {
    pub(crate) stream: &'a [u8],
    pub(crate) biff: Biff,
    pub(crate) dec: Decoder,
    pub(crate) date1904: bool,
    pub(crate) sst: Vec<String>,
    pub(crate) styles: StyleTable,
    pub(crate) sheets: Vec<BoundSheet>,
}

/// The BIFF version from the BOF record at the start of the stream.
fn biff_version(stream: &[u8]) -> Result<Biff, Error> {
    if stream.len() < 8 {
        return Err(Error::Corrupt(format!(
            "workbook stream is {} bytes",
            stream.len()
        )));
    }
    match le16(stream, 0) {
        rec::BOF => match le16(stream, 4) {
            0x0600 => Ok(Biff::V8),
            0x0500 => Ok(Biff::V5),
            v => Err(Error::UnsupportedVersion(format!("BOF version {v:#06x}"))),
        },
        rec::BOF2 => Err(Error::UnsupportedVersion("BIFF2".into())),
        rec::BOF3 => Err(Error::UnsupportedVersion("BIFF3".into())),
        rec::BOF4 => Err(Error::UnsupportedVersion("BIFF4".into())),
        id => Err(Error::Corrupt(format!(
            "workbook stream starts with record {id:#06x}, not BOF"
        ))),
    }
}

pub(crate) fn parse_workbook(stream: &[u8]) -> Result<Workbook, Error> {
    let biff = biff_version(stream)?;
    let mut w = WbParser {
        stream,
        biff,
        dec: Decoder::for_code_page(1252),
        date1904: false,
        sst: Vec::new(),
        styles: StyleTable::new(),
        sheets: Vec::new(),
    };
    w.parse_globals()?;
    w.styles.resolve();

    let mut wb = Workbook {
        date1904: w.date1904,
        default_font: w.styles.default_font(),
        ..Workbook::default()
    };
    for bs in &w.sheets {
        if bs.kind == SHEET_KIND_VBA {
            continue; // a VBA module is not a sheet
        }
        let mut sheet = Sheet {
            name: bs.name.clone(),
            visibility: match bs.state & 0x03 {
                1 => Visibility::Hidden,
                2 => Visibility::VeryHidden,
                _ => Visibility::Visible,
            },
            ..Sheet::default()
        };
        if bs.kind != SHEET_KIND_CHART {
            w.parse_sheet(bs, &mut sheet).map_err(|e| Error::Sheet {
                name: bs.name.clone(),
                source: Box::new(e),
            })?;
        }
        if sheet.default_col_width == 0.0 {
            sheet.default_col_width = omnidoc_xlsx::default_col_width_for(8, &wb.default_font);
        }
        wb.sheets.push(sheet);
    }
    Ok(wb)
}

impl WbParser<'_> {
    /// Reads the globals substream up to its EOF.
    fn parse_globals(&mut self) -> Result<(), Error> {
        let mut rr = RecordReader::new(self.stream, 0);
        // The BOF that biff_version read.
        rr.next_record()?;
        loop {
            let Some(r) = rr.next_record()? else {
                return Err(Error::Corrupt("workbook globals have no EOF record".into()));
            };
            match r.id {
                rec::EOF => return Ok(()),
                rec::FILE_PASS => return Err(Error::Encrypted),
                rec::CODE_PAGE => {
                    if r.data.len() >= 2 {
                        self.dec = Decoder::for_code_page(le16(&r.data, 0));
                    }
                }
                rec::DATE_MODE => {
                    self.date1904 = r.data.len() >= 2 && le16(&r.data, 0) == 1;
                }
                rec::BOUND_SHEET => self.parse_bound_sheet(&r)?,
                rec::SST => self.parse_sst(&r),
                rec::FORMAT | rec::FORMAT4 => self.parse_format(&r),
                rec::FONT => self.parse_font(&r)?,
                rec::XF => self.parse_xf(&r)?,
                rec::PALETTE => self.parse_palette(&r),
                _ => {}
            }
        }
    }

    fn parse_bound_sheet(&mut self, r: &Record<'_>) -> Result<(), Error> {
        let mut c = Cursor::new(r);
        let offset = c.u32();
        let state = c.u8();
        let kind = c.u8();
        let name = match self.biff {
            Biff::V8 => c.unicode_string(true),
            Biff::V5 => self.byte_string(&mut c, 1),
        };
        if c.bad {
            return Err(Error::Corrupt("BOUNDSHEET record too short".into()));
        }
        self.sheets.push(BoundSheet {
            offset,
            state,
            kind,
            name,
        });
        Ok(())
    }

    /// Reads the shared string table. The strings may cross CONTINUE
    /// boundaries anywhere, inside their characters too. A table cut short
    /// keeps the strings read so far; a LABELSST past them shows "".
    fn parse_sst(&mut self, r: &Record<'_>) {
        let mut c = Cursor::new(r);
        c.u32(); // total references
        let unique = c.u32() as usize;
        // Each string takes at least 3 bytes, which bounds the allocation.
        self.sst = Vec::with_capacity(unique.min(c.left() / 3));
        while self.sst.len() < unique && c.left() > 0 && !c.bad {
            let n = usize::from(c.u16());
            let s = c.string_body(n);
            if c.bad {
                break;
            }
            self.sst.push(s);
        }
    }

    /// A BIFF5 byte string with a count of `count_bytes` bytes (1 or 2),
    /// through the code page.
    pub(crate) fn byte_string(&self, c: &mut Cursor<'_>, count_bytes: usize) -> String {
        let n = if count_bytes == 1 {
            usize::from(c.u8())
        } else {
            usize::from(c.u16())
        };
        self.dec.decode(c.bytes(n))
    }

    /// The string of a LABEL, RSTRING or STRING record.
    pub(crate) fn cell_string(&self, c: &mut Cursor<'_>) -> String {
        match self.biff {
            Biff::V8 => c.unicode_string(false),
            Biff::V5 => self.byte_string(c, 2),
        }
    }

    /// A FONT record. BIFF8 keeps the name as a ShortXLUnicodeString, BIFF5
    /// as a byte string in the code page.
    fn parse_font(&mut self, r: &Record<'_>) -> Result<(), Error> {
        let mut c = Cursor::new(r);
        let height_twips = c.u16();
        let grbit = c.u16();
        let color = c.u16();
        let weight = c.u16();
        c.u16(); // escapement
        let underline = c.u8();
        c.skip(3); // family, charset, reserved
        let name = match self.biff {
            Biff::V8 => c.unicode_string(true),
            Biff::V5 => self.byte_string(&mut c, 1),
        };
        if c.bad {
            return Err(Error::Corrupt("FONT record too short".into()));
        }
        self.styles.fonts.push(FontRec {
            height_twips,
            italic: grbit & 0x02 != 0,
            strike: grbit & 0x08 != 0,
            color,
            weight,
            underline,
            name,
        });
        Ok(())
    }

    /// An XF record in the BIFF8 (20-byte) or BIFF5 (16-byte) layout.
    fn parse_xf(&mut self, r: &Record<'_>) -> Result<(), Error> {
        let mut c = Cursor::new(r);
        let mut x = XfRec {
            font: c.u16(),
            num_fmt: c.u16(),
            ..XfRec::default()
        };
        let prot = c.u16();
        x.locked = prot & 0x01 != 0;
        x.hidden = prot & 0x02 != 0;
        // The masks keep each field in range, so the casts do not cut.
        match self.biff {
            Biff::V8 => {
                let al = c.u8();
                x.halign = al & 0x07;
                x.wrap = al & 0x08 != 0;
                x.valign = (al >> 4) & 0x07;
                x.rotation = i64::from(c.u8());
                let ind = c.u8();
                x.indent = ind & 0x0F;
                x.shrink = ind & 0x10 != 0;
                c.u8(); // used-attribute flags
                let b1 = c.u32();
                let b2 = c.u32();
                let fill = c.u16();
                x.dg_left = (b1 & 0x0F) as u8;
                x.dg_right = (b1 >> 4 & 0x0F) as u8;
                x.dg_top = (b1 >> 8 & 0x0F) as u8;
                x.dg_bottom = (b1 >> 12 & 0x0F) as u8;
                x.icv_left = (b1 >> 16 & 0x7F) as u16;
                x.icv_right = (b1 >> 23 & 0x7F) as u16;
                x.diag_down = b1 >> 30 & 1 != 0;
                x.diag_up = b1 >> 31 & 1 != 0;
                x.icv_top = (b2 & 0x7F) as u16;
                x.icv_bottom = (b2 >> 7 & 0x7F) as u16;
                x.icv_diag = (b2 >> 14 & 0x7F) as u16;
                x.dg_diag = (b2 >> 21 & 0x0F) as u8;
                x.pattern = (b2 >> 26 & 0x3F) as u8;
                x.icv_fore = fill & 0x7F;
                x.icv_back = fill >> 7 & 0x7F;
            }
            Biff::V5 => {
                let al = c.u16();
                x.halign = (al & 0x07) as u8;
                x.wrap = al & 0x08 != 0;
                x.valign = (al >> 4 & 0x07) as u8;
                x.rotation = match al >> 8 & 0x03 {
                    1 => 255, // stacked letters
                    2 => 90,
                    3 => 180, // 90° clockwise, as OOXML numbers it
                    _ => 0,
                };
                let b1 = c.u32();
                let b2 = c.u32();
                x.icv_fore = (b1 & 0x7F) as u16;
                x.icv_back = (b1 >> 7 & 0x7F) as u16;
                x.pattern = (b1 >> 16 & 0x3F) as u8;
                x.dg_bottom = (b1 >> 22 & 0x07) as u8;
                x.icv_bottom = (b1 >> 25 & 0x7F) as u16;
                x.dg_top = (b2 & 0x07) as u8;
                x.dg_left = (b2 >> 3 & 0x07) as u8;
                x.dg_right = (b2 >> 6 & 0x07) as u8;
                x.icv_top = (b2 >> 9 & 0x7F) as u16;
                x.icv_left = (b2 >> 16 & 0x7F) as u16;
                x.icv_right = (b2 >> 23 & 0x7F) as u16;
            }
        }
        if c.bad {
            return Err(Error::Corrupt("XF record too short".into()));
        }
        self.styles.xfs.push(x);
        Ok(())
    }

    /// A PALETTE record: it replaces the colours from index 8.
    fn parse_palette(&mut self, r: &Record<'_>) {
        let mut c = Cursor::new(r);
        let n = usize::from(c.u16());
        for slot in self.styles.palette.iter_mut().take(n) {
            if c.left() < 4 {
                break;
            }
            let b = c.bytes(4);
            *slot = format!("{:02X}{:02X}{:02X}", b[0], b[1], b[2]);
        }
    }

    /// A FORMAT record: a number-format id and its code.
    fn parse_format(&mut self, r: &Record<'_>) {
        let mut c = Cursor::new(r);
        let id = c.u16();
        let code = match self.biff {
            Biff::V8 => c.unicode_string(false),
            Biff::V5 => self.byte_string(&mut c, 1),
        };
        if !c.bad {
            self.styles.custom_fmt.insert(id, code);
        }
    }
}
