//! Item properties (ipco, ipma). Port of Go `props.go`.

use std::collections::BTreeMap;

use crate::boxes::{find_box, full_box, scan_boxes, BoxSpan, Cursor};
use crate::meta::MAX_ITEMS;
use crate::Error;

const MAX_PROPERTIES: usize = 10000;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Ispe {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Clap {
    pub width_n: u32,
    pub width_d: u32,
    pub height_n: u32,
    pub height_d: u32,
    pub horiz_n: i32,
    pub horiz_d: u32,
    pub vert_n: i32,
    pub vert_d: u32,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Colr {
    pub colour_type: [u8; 4],
    pub primaries: u16,
    pub matrix: u16,
    pub full_range: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum PropKind {
    Ispe(Ispe),
    /// Rotation anti-clockwise in quarter turns.
    Irot(u8),
    /// The mirror axis: 0 vertical, 1 horizontal.
    Imir(u8),
    Clap(Clap),
    Colr(Colr),
    Pixi(Vec<u8>),
    AuxC(Vec<u8>),
    HvcC(Vec<u8>),
    Other,
}

#[derive(Debug, Clone)]
pub(crate) struct Prop {
    pub typ: [u8; 4],
    pub kind: PropKind,
}

impl Prop {
    pub fn recognized(&self) -> bool {
        matches!(
            &self.typ,
            b"ispe"
                | b"irot"
                | b"imir"
                | b"clap"
                | b"colr"
                | b"pixi"
                | b"auxC"
                | b"hvcC"
                | b"pasp"
                | b"rloc"
                | b"lsel"
        )
    }
}

fn parse_prop(b: BoxSpan<'_>) -> Result<Prop, Error> {
    let kind = match &b.typ {
        b"ispe" => {
            let (_, _, rest) = full_box(b.payload)?;
            let mut c = Cursor::new(rest, "ispe");
            let ispe = Ispe {
                width: c.u32(),
                height: c.u32(),
            };
            c.err()?;
            PropKind::Ispe(ispe)
        }
        b"irot" => {
            let mut c = Cursor::new(b.payload, "irot");
            let v = c.u8() & 3;
            c.err()?;
            PropKind::Irot(v)
        }
        b"imir" => {
            let mut c = Cursor::new(b.payload, "imir");
            let v = c.u8() & 1;
            c.err()?;
            PropKind::Imir(v)
        }
        b"clap" => {
            let mut c = Cursor::new(b.payload, "clap");
            let cl = Clap {
                width_n: c.u32(),
                width_d: c.u32(),
                height_n: c.u32(),
                height_d: c.u32(),
                horiz_n: c.u32() as i32,
                horiz_d: c.u32(),
                vert_n: c.u32() as i32,
                vert_d: c.u32(),
            };
            c.err()?;
            PropKind::Clap(cl)
        }
        b"colr" => {
            let mut c = Cursor::new(b.payload, "colr");
            let mut col = Colr {
                colour_type: c.fourcc(),
                ..Default::default()
            };
            match &col.colour_type {
                b"nclx" => {
                    col.primaries = c.u16();
                    c.u16();
                    col.matrix = c.u16();
                    col.full_range = c.u8() >> 7 == 1;
                }
                b"rICC" | b"prof" => {
                    let n = c.remaining();
                    c.take(n);
                }
                _ => {}
            }
            c.err()?;
            PropKind::Colr(col)
        }
        b"pixi" => {
            let (_, _, rest) = full_box(b.payload)?;
            let mut c = Cursor::new(rest, "pixi");
            let n = c.u8();
            let bits: Vec<u8> = (0..n).map(|_| c.u8()).collect();
            c.err()?;
            PropKind::Pixi(bits)
        }
        b"auxC" => {
            let (_, _, rest) = full_box(b.payload)?;
            let mut c = Cursor::new(rest, "auxC");
            let s = c.cstring().to_vec();
            c.err()?;
            PropKind::AuxC(s)
        }
        b"hvcC" => PropKind::HvcC(b.payload.to_vec()),
        _ => PropKind::Other,
    };
    Ok(Prop { typ: b.typ, kind })
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PropAssoc {
    pub index: u16,
    pub essential: bool,
}

pub(crate) type Assocs = BTreeMap<u32, Vec<PropAssoc>>;

pub(crate) fn parse_iprp(payload: &[u8]) -> Result<(Vec<Prop>, Assocs), Error> {
    let boxes = scan_boxes(payload)?;
    let ipco = find_box(&boxes, b"ipco").ok_or(Error::Invalid("iprp without ipco"))?;
    let children = scan_boxes(ipco.payload)?;
    if children.len() > MAX_PROPERTIES {
        return Err(Error::InvalidValue {
            what: "property count",
            value: children.len() as u64,
        });
    }
    let props = children
        .into_iter()
        .map(parse_prop)
        .collect::<Result<Vec<_>, _>>()?;
    let mut assocs = Assocs::new();
    for b in boxes.iter().filter(|b| &b.typ == b"ipma") {
        let (version, flags, rest) = full_box(b.payload)?;
        let mut c = Cursor::new(rest, "ipma");
        let entry_count = c.u32();
        if entry_count > MAX_ITEMS {
            return Err(Error::InvalidValue {
                what: "ipma entry count",
                value: u64::from(entry_count),
            });
        }
        let mut i = 0;
        while i < entry_count && !c.failed {
            let item_id = if version < 1 {
                u32::from(c.u16())
            } else {
                c.u32()
            };
            let n = c.u8();
            let list = (0..n)
                .map(|_| {
                    if flags & 1 != 0 {
                        let v = c.u16();
                        PropAssoc {
                            index: v & 0x7fff,
                            essential: v & 0x8000 != 0,
                        }
                    } else {
                        let v = c.u8();
                        PropAssoc {
                            index: u16::from(v & 0x7f),
                            essential: v & 0x80 != 0,
                        }
                    }
                })
                .collect();
            assocs.insert(item_id, list);
            i += 1;
        }
        c.err()?;
    }
    Ok((props, assocs))
}
