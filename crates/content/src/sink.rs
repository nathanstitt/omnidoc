use omnidoc_render::Path;

/// One shown glyph, for text extraction.
#[derive(Debug, Clone, PartialEq)]
pub struct TextGlyph {
    /// The source character; 0 if the font gives none.
    pub rune: u32,
    /// The glyph origin (the pen position on the baseline) in device space.
    pub x: f64,
    pub y: f64,
    /// The effective font size in device units.
    pub size_pt: f64,
    /// The advance along the baseline in device units.
    pub advance: f64,
    /// The single-byte space (code 32).
    pub is_space: bool,
    /// An identity for the font, to group runs: the address of the glyph
    /// source. 0 if there is no font.
    pub font_id: usize,
    /// The font is bold or italic ([`GlyphSource::style`](crate::GlyphSource::style)).
    pub bold: bool,
    pub italic: bool,
    /// The direction of the baseline in device space (y down), to the
    /// nearest quarter turn clockwise: 0 to the right, 1 down (Latin text
    /// in vertical writing), 2 to the left (upside down), 3 up.
    pub rotation: u8,
}

/// The quarter turn of a baseline direction in device space (y down).
pub(crate) fn quarter_turn(dx: f64, dy: f64) -> u8 {
    if dx.abs() >= dy.abs() {
        if dx >= 0.0 {
            0
        } else {
            2
        }
    } else if dy > 0.0 {
        1
    } else {
        3
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VectorKind {
    Fill,
    Stroke,
}

/// One painted path, for the extraction of rules and boxes.
#[derive(Debug, Clone, PartialEq)]
pub struct VectorOp {
    pub kind: VectorKind,
    /// The path in device space.
    pub path: Path,
    /// The stroke width in device units; 0 for a fill.
    pub stroke_width: f64,
}
