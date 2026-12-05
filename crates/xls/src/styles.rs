//! FONT, XF, FORMAT and PALETTE records, and the resolved style of each XF.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use omnidoc_xlsx::{numfmt, Alignment, Border, Color, Edge, Fill, Font, Protection, Style};

/// Excel's default palette for indices 8–63 ([MS-XLS] §2.5.161). A PALETTE
/// record replaces it.
const DEFAULT_PALETTE: [&str; 56] = [
    "000000", "FFFFFF", "FF0000", "00FF00", "0000FF", "FFFF00", "FF00FF", "00FFFF", //
    "800000", "008000", "000080", "808000", "800080", "008080", "C0C0C0", "808080", //
    "9999FF", "993366", "FFFFCC", "CCFFFF", "660066", "FF8080", "0066CC", "CCCCFF", //
    "000080", "FF00FF", "FFFF00", "00FFFF", "800080", "800000", "008080", "0000FF", //
    "00CCFF", "CCFFFF", "CCFFCC", "FFFF99", "99CCFF", "FF99CC", "CC99FF", "FFCC99", //
    "3366FF", "33CCCC", "99CC00", "FFCC00", "FF9900", "FF6600", "666699", "969696", //
    "003366", "339966", "003300", "333300", "993300", "993366", "333399", "333333",
];

/// Indices 0–7, which no PALETTE record changes.
const FIXED_COLORS: [&str; 8] = [
    "000000", "FFFFFF", "FF0000", "00FF00", "0000FF", "FFFF00", "FF00FF", "00FFFF",
];

const H_ALIGN: [&str; 8] = [
    "",
    "left",
    "center",
    "right",
    "fill",
    "justify",
    "centerContinuous",
    "distributed",
];

const V_ALIGN: [&str; 8] = ["top", "center", "", "justify", "distributed", "", "", ""];

/// BIFF line styles by number, as OOXML names them.
const BORDER_STYLES: [&str; 14] = [
    "",
    "thin",
    "medium",
    "dashed",
    "dotted",
    "thick",
    "double",
    "hair",
    "mediumDashed",
    "dashDot",
    "mediumDashDot",
    "dashDotDot",
    "mediumDashDotDot",
    "slantDashDot",
];

/// BIFF fill patterns by number, as OOXML names them.
const FILL_PATTERNS: [&str; 19] = [
    "",
    "solid",
    "mediumGray",
    "darkGray",
    "lightGray",
    "darkHorizontal",
    "darkVertical",
    "darkDown",
    "darkUp",
    "darkGrid",
    "darkTrellis",
    "lightHorizontal",
    "lightVertical",
    "lightDown",
    "lightUp",
    "lightGrid",
    "lightTrellis",
    "gray125",
    "gray0625",
];

/// A FONT record.
#[derive(Clone, Default)]
pub(crate) struct FontRec {
    pub(crate) height_twips: u16,
    pub(crate) italic: bool,
    pub(crate) strike: bool,
    pub(crate) color: u16,
    pub(crate) weight: u16,
    pub(crate) underline: u8,
    pub(crate) name: String,
}

/// An XF record, from the BIFF8 or the BIFF5 layout.
#[derive(Clone, Default)]
pub(crate) struct XfRec {
    pub(crate) font: u16,
    pub(crate) num_fmt: u16,
    pub(crate) locked: bool,
    pub(crate) hidden: bool,
    pub(crate) halign: u8,
    pub(crate) valign: u8,
    pub(crate) wrap: bool,
    pub(crate) shrink: bool,
    pub(crate) indent: u8,
    pub(crate) rotation: i64,
    pub(crate) dg_left: u8,
    pub(crate) dg_right: u8,
    pub(crate) dg_top: u8,
    pub(crate) dg_bottom: u8,
    pub(crate) dg_diag: u8,
    pub(crate) icv_left: u16,
    pub(crate) icv_right: u16,
    pub(crate) icv_top: u16,
    pub(crate) icv_bottom: u16,
    pub(crate) icv_diag: u16,
    pub(crate) diag_down: bool,
    pub(crate) diag_up: bool,
    pub(crate) pattern: u8,
    pub(crate) icv_fore: u16,
    pub(crate) icv_back: u16,
}

static ZERO_STYLE: LazyLock<Arc<Style>> = LazyLock::new(Arc::default);

/// The formatting records of a workbook and the resolved style of each XF.
pub(crate) struct StyleTable {
    pub(crate) palette: [String; 56],
    pub(crate) fonts: Vec<FontRec>,
    pub(crate) xfs: Vec<XfRec>,
    pub(crate) custom_fmt: HashMap<u16, String>,
    pub(crate) resolved: Vec<Arc<Style>>,
}

impl StyleTable {
    pub(crate) fn new() -> Self {
        StyleTable {
            palette: DEFAULT_PALETTE.map(String::from),
            fonts: Vec::new(),
            xfs: Vec::new(),
            custom_fmt: HashMap::new(),
            resolved: Vec::new(),
        }
    }

    /// The model colour of an index. Indices 0–63 carry the palette RGB and
    /// the index; 64, 65 and 0x7FFF (the system colours and "automatic")
    /// are automatic.
    pub(crate) fn color(&self, icv: u16) -> Color {
        let rgb = match icv {
            0..8 => FIXED_COLORS[usize::from(icv)].to_string(),
            8..64 => self.palette[usize::from(icv - 8)].clone(),
            _ => {
                return Color {
                    auto: true,
                    ..Color::default()
                };
            }
        };
        Color {
            rgb,
            indexed: Some(i64::from(icv)),
            ..Color::default()
        }
    }

    /// FONT record `ifnt`. BIFF numbers the fonts 0, 1, 2, 3, 5, 6, …: there
    /// is no font 4, so an index of 4 or more is record `ifnt - 1`.
    fn font_at(&self, ifnt: u16) -> Option<&FontRec> {
        let i = if ifnt >= 4 { ifnt - 1 } else { ifnt };
        self.fonts.get(usize::from(i))
    }

    fn model_font(&self, f: &FontRec) -> Font {
        let underline = match f.underline {
            0x01 => "single",
            0x02 => "double",
            0x21 => "singleAccounting",
            0x22 => "doubleAccounting",
            _ => "",
        };
        Font {
            bold: f.weight >= 700,
            italic: f.italic,
            strike: f.strike,
            underline: underline.to_string(),
            size: f64::from(f.height_twips) / 20.0,
            name: f.name.clone(),
            color: self.color(f.color),
        }
    }

    /// The font of the Normal style: FONT record 0.
    pub(crate) fn default_font(&self) -> Font {
        self.font_at(0)
            .map(|f| self.model_font(f))
            .unwrap_or_default()
    }

    fn edge(&self, dg: u8, icv: u16) -> Edge {
        match BORDER_STYLES.get(usize::from(dg)) {
            Some(style) if dg != 0 => Edge {
                style: style.to_string(),
                color: self.color(icv),
            },
            _ => Edge::default(),
        }
    }

    /// Builds the style of every XF. It runs once, after the globals.
    pub(crate) fn resolve(&mut self) {
        let def = self.default_font();
        let resolved = self
            .xfs
            .iter()
            .map(|x| {
                let mut font = self
                    .font_at(x.font)
                    .map(|f| self.model_font(f))
                    .unwrap_or_default();
                if font.size == 0.0 {
                    font.size = def.size;
                }
                if font.name.is_empty() {
                    font.name.clone_from(&def.name);
                }
                let fill = match FILL_PATTERNS.get(usize::from(x.pattern)) {
                    Some(pattern) if x.pattern != 0 => Fill {
                        pattern: pattern.to_string(),
                        fg: self.color(x.icv_fore),
                        bg: self.color(x.icv_back),
                    },
                    _ => Fill::default(),
                };
                Arc::new(Style {
                    font,
                    fill,
                    alignment: Alignment {
                        horizontal: H_ALIGN[usize::from(x.halign & 7)].to_string(),
                        vertical: V_ALIGN[usize::from(x.valign & 7)].to_string(),
                        wrap_text: x.wrap,
                        indent: i64::from(x.indent),
                        text_rotation: x.rotation,
                        shrink_to_fit: x.shrink,
                    },
                    border: Border {
                        left: self.edge(x.dg_left, x.icv_left),
                        right: self.edge(x.dg_right, x.icv_right),
                        top: self.edge(x.dg_top, x.icv_top),
                        bottom: self.edge(x.dg_bottom, x.icv_bottom),
                        diagonal: self.edge(x.dg_diag, x.icv_diag),
                        diagonal_down: x.diag_down && x.dg_diag != 0,
                        diagonal_up: x.diag_up && x.dg_diag != 0,
                    },
                    num_fmt_id: i64::from(x.num_fmt),
                    num_fmt: self.structured_code(x.num_fmt).to_string(),
                    protection: (!x.locked || x.hidden).then_some(Protection {
                        locked: x.locked,
                        hidden: x.hidden,
                    }),
                })
            })
            .collect();
        self.resolved = resolved;
    }

    /// The resolved style of XF `ixfe`, or the zero style when the index is
    /// out of range.
    pub(crate) fn style_for(&self, ixfe: usize) -> Arc<Style> {
        self.resolved
            .get(ixfe)
            .unwrap_or_else(|| &ZERO_STYLE)
            .clone()
    }

    pub(crate) fn num_fmt_of(&self, ixfe: usize) -> u16 {
        self.xfs.get(ixfe).map_or(0, |x| x.num_fmt)
    }

    /// The code that the display formatter uses: a FORMAT record first, else
    /// the builtin subset that pkg/xlsx consults (dates, times, percents).
    pub(crate) fn display_code(&self, ixfe: usize) -> &str {
        let id = self.num_fmt_of(ixfe);
        match self.custom_fmt.get(&id) {
            Some(code) => code,
            None => numfmt::builtin_display(i64::from(id)).unwrap_or(""),
        }
    }

    /// The code of `Style::num_fmt` and of date typing: a FORMAT record
    /// first, else the full builtin table.
    pub(crate) fn structured_code(&self, id: u16) -> &str {
        match self.custom_fmt.get(&id) {
            Some(code) => code,
            None => numfmt::builtin(i64::from(id)).unwrap_or(""),
        }
    }
}
