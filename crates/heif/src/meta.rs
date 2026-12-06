//! The file and meta boxes: brands, items, locations, references and
//! properties. Port of Go `meta.go` and `item.go`.

use std::collections::BTreeMap;

use crate::boxes::{find_box, full_box, scan_boxes, Cursor};
use crate::props::{parse_iprp, Assocs, Clap, Colr, Ispe, Prop, PropKind};
use crate::Error;

pub(crate) const MAX_ITEMS: u32 = 10000;
const MAX_EXTENTS: u16 = 4096;
const MAX_REFS: u16 = 10000;
pub(crate) const MAX_DIM: u32 = 32768;
pub(crate) const MAX_PIXELS: u64 = 1 << 28;

#[derive(Debug, Clone)]
pub(crate) struct ItemRef {
    pub typ: [u8; 4],
    pub to_ids: Vec<u32>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct LocExtent {
    pub offset: u64,
    pub length: u64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Item {
    pub id: u32,
    /// `hvc1`, `grid`, `Exif`, …; empty for an item with no infe.
    pub item_type: Vec<u8>,
    pub construction_method: u8,
    pub data_ref_index: u16,
    pub base_offset: u64,
    pub extents: Vec<LocExtent>,
    pub ispe: Option<Ispe>,
    pub irot: u8,
    pub imir: Option<u8>,
    pub clap: Option<Clap>,
    pub colr: Option<Colr>,
    pub pixi: Option<Vec<u8>>,
    pub aux_type: Vec<u8>,
    pub hvcc: Option<Vec<u8>>,
    pub unknown_essential: bool,
    pub protected: bool,
    pub refs: Vec<ItemRef>,
}

pub(crate) struct Container<'a> {
    pub file: &'a [u8],
    pub major_brand: [u8; 4],
    pub compat: Vec<[u8; 4]>,
    pub primary_id: u32,
    /// By id; Go has a map, iterated in random order. This is in id order.
    pub items: BTreeMap<u32, Item>,
    pub idat: &'a [u8],
}

fn heif_brand(b: &[u8; 4]) -> bool {
    matches!(
        b,
        b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" | b"hevm" | b"hevs"
    )
}

pub(crate) fn parse_container(data: &[u8]) -> Result<Container<'_>, Error> {
    let boxes = scan_boxes(data)?;
    let ftyp = find_box(&boxes, b"ftyp").ok_or(Error::Invalid("missing ftyp box"))?;
    let mut fc = Cursor::new(ftyp.payload, "ftyp");
    let major_brand = fc.fourcc();
    fc.u32();
    let mut compat = Vec::new();
    while fc.remaining() >= 4 {
        compat.push(fc.fourcc());
    }
    fc.err()?;
    let mut c = Container {
        file: data,
        major_brand,
        compat,
        primary_id: 0,
        items: BTreeMap::new(),
        idat: &[],
    };
    let supported = std::iter::once(&c.major_brand)
        .chain(&c.compat)
        .any(|b| heif_brand(b) || b == b"mif1");
    if !supported {
        if c.major_brand == *b"msf1" || c.compat.contains(b"msf1") {
            return Err(Error::Unsupported("HEIF image sequence (msf1)"));
        }
        return Err(Error::UnsupportedType {
            what: "brand (not an HEVC-coded still image)",
            four_cc: crate::four_cc(&c.major_brand),
        });
    }
    let meta = find_box(&boxes, b"meta").ok_or(Error::Invalid("missing meta box"))?;
    c.parse_meta(meta.payload)?;
    Ok(c)
}

impl<'a> Container<'a> {
    fn parse_meta(&mut self, payload: &'a [u8]) -> Result<(), Error> {
        let (_, _, rest) = full_box(payload)?;
        let boxes = scan_boxes(rest)?;
        if let Some(hdlr) = find_box(&boxes, b"hdlr") {
            let (_, _, hrest) = full_box(hdlr.payload)?;
            let mut hc = Cursor::new(hrest, "hdlr");
            hc.u32();
            let ht = hc.fourcc();
            if &ht != b"pict" {
                return Err(Error::UnsupportedType {
                    what: "meta handler (not a still image)",
                    four_cc: crate::four_cc(&ht),
                });
            }
        }
        let pitm =
            find_box(&boxes, b"pitm").ok_or(Error::Invalid("missing pitm (primary item)"))?;
        let (pv, _, prest) = full_box(pitm.payload)?;
        let mut pc = Cursor::new(prest, "pitm");
        self.primary_id = if pv == 0 {
            u32::from(pc.u16())
        } else {
            pc.u32()
        };
        pc.err()?;
        if let Some(idat) = find_box(&boxes, b"idat") {
            self.idat = idat.payload;
        }
        if let Some(iinf) = find_box(&boxes, b"iinf") {
            self.parse_iinf(iinf.payload)?;
        }
        if let Some(iloc) = find_box(&boxes, b"iloc") {
            self.parse_iloc(iloc.payload)?;
        }
        if let Some(iref) = find_box(&boxes, b"iref") {
            self.parse_iref(iref.payload)?;
        }
        if let Some(iprp) = find_box(&boxes, b"iprp") {
            let (props, assocs) = parse_iprp(iprp.payload)?;
            self.apply_props(&props, &assocs);
        }
        Ok(())
    }

    /// The item with this id; a new item if there is none.
    fn item_by_id(&mut self, id: u32) -> Result<&mut Item, Error> {
        if !self.items.contains_key(&id) && self.items.len() >= MAX_ITEMS as usize {
            return Err(Error::InvalidValue {
                what: "item count above",
                value: u64::from(MAX_ITEMS),
            });
        }
        Ok(self.items.entry(id).or_insert_with(|| Item {
            id,
            ..Default::default()
        }))
    }

    fn parse_iinf(&mut self, payload: &[u8]) -> Result<(), Error> {
        let (version, _, rest) = full_box(payload)?;
        let mut cur = Cursor::new(rest, "iinf");
        let count = if version == 0 {
            u32::from(cur.u16())
        } else {
            cur.u32()
        };
        if count > MAX_ITEMS {
            return Err(Error::InvalidValue {
                what: "iinf item count",
                value: u64::from(count),
            });
        }
        cur.err()?;
        for b in scan_boxes(&rest[cur.off..])?
            .iter()
            .filter(|b| &b.typ == b"infe")
        {
            let (iv, iflags, irest) = full_box(b.payload)?;
            if iv < 2 {
                return Err(Error::UnsupportedValue {
                    what: "infe version",
                    value: u64::from(iv),
                });
            }
            let mut ic = Cursor::new(irest, "infe");
            let id = if iv == 2 {
                u32::from(ic.u16())
            } else {
                ic.u32()
            };
            let protection = ic.u16();
            let item_type = ic.fourcc();
            ic.err()?;
            let it = self.item_by_id(id)?;
            it.item_type = item_type.to_vec();
            // `hidden` (iflags & 1) has no effect on the decode.
            let _ = iflags;
            it.protected = protection != 0;
        }
        Ok(())
    }

    fn parse_iloc(&mut self, payload: &[u8]) -> Result<(), Error> {
        let (version, _, rest) = full_box(payload)?;
        if version > 2 {
            return Err(Error::UnsupportedValue {
                what: "iloc version",
                value: u64::from(version),
            });
        }
        let mut cur = Cursor::new(rest, "iloc");
        let sizes = cur.u16();
        let offset_size = usize::from(sizes >> 12 & 0xf);
        let length_size = usize::from(sizes >> 8 & 0xf);
        let base_offset_size = usize::from(sizes >> 4 & 0xf);
        let index_size = if version >= 1 {
            usize::from(sizes & 0xf)
        } else {
            0
        };
        for s in [offset_size, length_size, base_offset_size, index_size] {
            if s != 0 && s != 4 && s != 8 {
                return Err(Error::InvalidValue {
                    what: "iloc field size",
                    value: s as u64,
                });
            }
        }
        let count = if version < 2 {
            u32::from(cur.u16())
        } else {
            cur.u32()
        };
        if count > MAX_ITEMS {
            return Err(Error::InvalidValue {
                what: "iloc item count",
                value: u64::from(count),
            });
        }
        let mut i = 0;
        while i < count && !cur.failed {
            let id = if version < 2 {
                u32::from(cur.u16())
            } else {
                cur.u32()
            };
            let method = if version >= 1 {
                (cur.u16() & 0xf) as u8
            } else {
                0
            };
            let data_ref = cur.u16();
            let base = cur.uint(base_offset_size);
            let extent_count = cur.u16();
            if extent_count > MAX_EXTENTS {
                return Err(Error::InvalidValue {
                    what: "iloc extent count",
                    value: u64::from(extent_count),
                });
            }
            let extents: Vec<LocExtent> = (0..extent_count)
                .map(|_| {
                    cur.uint(index_size);
                    LocExtent {
                        offset: cur.uint(offset_size),
                        length: cur.uint(length_size),
                    }
                })
                .collect();
            if cur.failed {
                break;
            }
            let it = self.item_by_id(id)?;
            it.construction_method = method;
            it.data_ref_index = data_ref;
            it.base_offset = base;
            it.extents = extents;
            i += 1;
        }
        cur.err()
    }

    fn parse_iref(&mut self, payload: &[u8]) -> Result<(), Error> {
        let (version, _, rest) = full_box(payload)?;
        for b in scan_boxes(rest)? {
            let mut cur = Cursor::new(b.payload, "iref");
            let from = if version == 0 {
                u32::from(cur.u16())
            } else {
                cur.u32()
            };
            let n = cur.u16();
            if n > MAX_REFS {
                return Err(Error::InvalidValue {
                    what: "iref reference count",
                    value: u64::from(n),
                });
            }
            let to: Vec<u32> = (0..n)
                .map(|_| {
                    if version == 0 {
                        u32::from(cur.u16())
                    } else {
                        cur.u32()
                    }
                })
                .collect();
            cur.err()?;
            self.item_by_id(from)?.refs.push(ItemRef {
                typ: b.typ,
                to_ids: to,
            });
        }
        Ok(())
    }

    fn apply_props(&mut self, props: &[Prop], assocs: &Assocs) {
        for (&id, list) in assocs {
            let Ok(it) = self.item_by_id(id) else {
                return;
            };
            for a in list {
                if a.index == 0 {
                    continue;
                }
                let Some(p) = props.get(usize::from(a.index) - 1) else {
                    it.unknown_essential = it.unknown_essential || a.essential;
                    continue;
                };
                if !p.recognized() && a.essential {
                    it.unknown_essential = true;
                }
                match &p.kind {
                    PropKind::Ispe(v) => it.ispe = Some(*v),
                    PropKind::Irot(v) => it.irot = *v,
                    PropKind::Imir(v) => it.imir = Some(*v),
                    PropKind::Clap(v) => it.clap = Some(*v),
                    PropKind::Colr(v) => it.colr = Some(v.clone()),
                    PropKind::Pixi(v) => it.pixi = Some(v.clone()),
                    // Go tests `auxC != ""`: an empty type changes nothing.
                    PropKind::AuxC(v) if !v.is_empty() => it.aux_type = v.clone(),
                    PropKind::HvcC(v) => it.hvcc = Some(v.clone()),
                    _ => {}
                }
            }
        }
    }

    /// The bytes of an item.
    pub fn payload(&self, it: &Item) -> Result<std::borrow::Cow<'a, [u8]>, Error> {
        if it.data_ref_index != 0 {
            return Err(Error::UnsupportedItem {
                id: it.id,
                problem: "stored in an external data reference",
            });
        }
        let src = match it.construction_method {
            0 => self.file,
            1 => self.idat,
            m => {
                return Err(Error::UnsupportedValue {
                    what: "iloc construction method",
                    value: u64::from(m),
                })
            }
        };
        if it.extents.is_empty() {
            return Err(Error::Item {
                id: it.id,
                problem: "has no location",
            });
        }
        let mut total: u64 = 0;
        for e in &it.extents {
            total = total.wrapping_add(e.length);
            if total > src.len() as u64 {
                return Err(Error::Item {
                    id: it.id,
                    problem: "extents exceed the data size",
                });
            }
        }
        if it.extents.len() == 1 {
            return Ok(std::borrow::Cow::Borrowed(extent_bytes(
                src,
                it,
                it.extents[0],
            )?));
        }
        let mut out = Vec::with_capacity(total as usize);
        for &e in &it.extents {
            out.extend_from_slice(extent_bytes(src, it, e)?);
        }
        Ok(std::borrow::Cow::Owned(out))
    }

    pub fn primary(&self) -> Result<&Item, Error> {
        self.items
            .get(&self.primary_id)
            .filter(|it| !it.item_type.is_empty())
            .ok_or(Error::ItemNotFound {
                role: "primary",
                id: self.primary_id,
            })
    }

    /// The alpha plane item of an image.
    pub fn alpha_aux_for(&self, id: u32) -> Option<&Item> {
        self.items.values().find(|it| {
            is_alpha_aux(&it.aux_type)
                && it
                    .refs
                    .iter()
                    .any(|r| &r.typ == b"auxl" && r.to_ids.contains(&id))
        })
    }

    /// The grid of a grid item and its tiles, in order.
    pub fn validate_grid(&self, it: &Item) -> Result<(GridBody, Vec<&Item>), Error> {
        let payload = self.payload(it)?;
        let g = parse_grid_body(&payload)?;
        let sources = it
            .refs
            .iter()
            .find(|r| &r.typ == b"dimg")
            .map_or(&[][..], |r| r.to_ids.as_slice());
        if sources.len() != g.rows * g.cols {
            return Err(Error::GridTiles {
                columns: g.cols,
                rows: g.rows,
                tiles: sources.len(),
            });
        }
        let mut tiles = Vec::with_capacity(sources.len());
        for &id in sources {
            let tile = self.items.get(&id).ok_or(Error::ItemNotFound {
                role: "grid tile",
                id,
            })?;
            check_decodable(tile)?;
            if tile.item_type != b"hvc1" {
                return Err(Error::UnsupportedType {
                    what: "grid tile item type",
                    four_cc: crate::four_cc(&tile.item_type),
                });
            }
            tiles.push(tile);
        }
        Ok((g, tiles))
    }
}

fn extent_bytes<'s>(src: &'s [u8], it: &Item, e: LocExtent) -> Result<&'s [u8], Error> {
    let start = it.base_offset.wrapping_add(e.offset);
    if start < it.base_offset {
        return Err(Error::Item {
            id: it.id,
            problem: "extent offset overflows",
        });
    }
    let len = src.len() as u64;
    if start > len {
        return Err(Error::Extent {
            id: it.id,
            start,
            end: start,
        });
    }
    let length = if e.length == 0 { len - start } else { e.length };
    let end = start.wrapping_add(length);
    if end < start || end > len {
        return Err(Error::Extent {
            id: it.id,
            start,
            end,
        });
    }
    Ok(&src[start as usize..end as usize])
}

pub(crate) fn check_decodable(it: &Item) -> Result<(), Error> {
    if it.protected {
        return Err(Error::UnsupportedItem {
            id: it.id,
            problem: "is protected",
        });
    }
    if it.unknown_essential {
        return Err(Error::UnsupportedItem {
            id: it.id,
            problem: "carries an unrecognized essential property",
        });
    }
    match it.item_type.as_slice() {
        b"hvc1" | b"grid" => Ok(()),
        b"av01" => Err(Error::Unsupported("AV1-coded item (AVIF)")),
        t => Err(Error::UnsupportedType {
            what: "item type",
            four_cc: crate::four_cc(t),
        }),
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GridBody {
    pub rows: usize,
    pub cols: usize,
    pub width: u32,
    pub height: u32,
}

pub(crate) fn parse_grid_body(payload: &[u8]) -> Result<GridBody, Error> {
    let mut c = Cursor::new(payload, "grid");
    let v = c.u8();
    if v != 0 {
        return Err(Error::UnsupportedValue {
            what: "grid version",
            value: u64::from(v),
        });
    }
    c.err()?;
    let flags = c.u8();
    let rows = usize::from(c.u8()) + 1;
    let cols = usize::from(c.u8()) + 1;
    let (width, height) = if flags & 1 != 0 {
        (c.u32(), c.u32())
    } else {
        (u32::from(c.u16()), u32::from(c.u16()))
    };
    c.err()?;
    Ok(GridBody {
        rows,
        cols,
        width,
        height,
    })
}

fn is_alpha_aux(aux_type: &[u8]) -> bool {
    aux_type == b"urn:mpeg:hevc:2015:auxid:1"
        || aux_type == b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha"
}
