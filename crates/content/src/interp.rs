use std::sync::Arc;

use omnidoc_pdf::{number, ContentItem, ContentScanner, Object};
use omnidoc_render::ErrorChain;
use omnidoc_render::{
    Device, FillPaint, FillRule, GroupMask, LineCap, LineJoin, Matrix, Path, Segment, StrokePaint,
};

use crate::marked::{share_extent, MarkedContent, MORE_TEXT_BUDGET};
use crate::resources::{Form, Resources, SoftMask, TintTransform};
use crate::sink::{quarter_turn, TextGlyph, VectorKind, VectorOp};
use crate::state::{color_from_components, with_alpha, Blend, ColorSpace, GState};
use crate::Glyph;

/// The limit on the nesting of form XObjects.
const MAX_FORM_DEPTH: usize = 16;
/// The operand stack keeps the last 64 operands.
const MAX_OPERANDS: usize = 64;

/// The tangent of the slant above which text is italic: about 6 degrees.
/// The italic fonts lean 9 to 15 degrees, and a synthetic oblique about 12.
const SYNTHETIC_SLANT: f64 = 0.1;

/// Options of an [`Interpreter`].
#[derive(Default)]
pub struct Options<'a> {
    /// The limit on the operators of one content stream; `None` is no
    /// limit.
    pub max_ops: Option<usize>,
    /// Gets each shown glyph (text extraction).
    pub text_sink: Option<&'a mut dyn FnMut(TextGlyph)>,
    /// Gets each painted path.
    pub graphics_sink: Option<&'a mut dyn FnMut(VectorOp)>,
}

/// Runs content streams against a device. Each construct that is skipped
/// or not supported is a `tracing` warning.
pub struct Interpreter<'d, 'o> {
    dev: &'d mut dyn Device,
    res: Option<Arc<dyn Resources>>,
    max_ops: Option<usize>,
    text_sink: Option<&'o mut dyn FnMut(TextGlyph)>,
    graphics_sink: Option<&'o mut dyn FnMut(VectorOp)>,
    /// The matrix from the default user space of the page to device space.
    base: Matrix,
    stack: Vec<GState>,
    gs: GState,
    /// The current path, in device space.
    path: Path,
    /// A `W` or `W*` that waits for the path-painting operator.
    pending_clip: Option<FillRule>,
    /// The current point in user space, for `v`.
    cur_user: (f64, f64),
    /// The open marked-content sequences, for `/ActualText`.
    marked: MarkedContent,
    /// The characters past the first of a glyph (a ligature, an emoji
    /// sequence) that the content stream can still give; past it a glyph
    /// gives its first character.
    more_text_left: usize,
    more_text_logged: bool,
}

fn num(operands: &[Object], i: usize) -> f64 {
    operands.get(i).and_then(number).unwrap_or(0.0)
}

/// The number as an integer (truncated; out of range saturates).
fn int_num(operands: &[Object], i: usize) -> i64 {
    num(operands, i) as i64
}

/// The last `n` operands as numbers. A missing operand, and an operand that
/// is not a number, is 0.
fn nums<const N: usize>(operands: &[Object]) -> [f64; N] {
    std::array::from_fn(|i| {
        (operands.len() + i)
            .checked_sub(N)
            .map_or(0.0, |idx| num(operands, idx))
    })
}

fn numeric_operands(operands: &[Object]) -> Vec<f64> {
    operands.iter().filter_map(number).collect()
}

/// The last string operand.
fn str_operand(operands: &[Object]) -> Option<&[u8]> {
    operands.iter().rev().find_map(|o| match o {
        Object::String(s) => Some(s.as_slice()),
        _ => None,
    })
}

/// The first name operand; empty if there is none.
fn name_operand(operands: &[Object]) -> String {
    operands
        .iter()
        .find_map(|o| match o {
            Object::Name(n) => Some(n.to_string()),
            _ => None,
        })
        .unwrap_or_default()
}

fn matrix_from_operands(operands: &[Object]) -> Option<Matrix> {
    if operands.len() < 6 {
        return None;
    }
    let [a, b, c, d, e, f] = nums::<6>(operands);
    Some(Matrix { a, b, c, d, e, f })
}

fn rule_for(op: &str) -> FillRule {
    if op.ends_with('*') {
        FillRule::EvenOdd
    } else {
        FillRule::NonZero
    }
}

fn color_space_by_name(name: &str) -> ColorSpace {
    match name {
        "DeviceGray" | "G" | "CalGray" => ColorSpace::DeviceGray,
        "DeviceRGB" | "RGB" | "CalRGB" | "Lab" => ColorSpace::DeviceRgb,
        "DeviceCMYK" | "CMYK" => ColorSpace::DeviceCmyk,
        "Pattern" => ColorSpace::Pattern,
        _ => ColorSpace::Other,
    }
}

fn resolve_color_n(
    cs: ColorSpace,
    tint: Option<&TintTransform>,
    comps: &[f64],
) -> omnidoc_render::Rgba8 {
    match tint {
        Some(tint) => {
            let alternate = match tint.alternate_comps {
                1 => ColorSpace::DeviceGray,
                4 => ColorSpace::DeviceCmyk,
                _ => ColorSpace::DeviceRgb,
            };
            color_from_components(alternate, &(tint.eval)(comps))
        }
        None => color_from_components(cs, comps),
    }
}

fn transform_outline(p: &Path, m: Matrix) -> Path {
    // The `continuation` flag is not kept: each segment is made again.
    let ap = |p: omnidoc_render::Point| m.apply(p.x, p.y);
    let mut out = Path::new();
    for seg in &p.segments {
        match *seg {
            Segment::MoveTo(p) => {
                let (x, y) = ap(p);
                out.move_to(x, y);
            }
            Segment::LineTo(p) => {
                let (x, y) = ap(p);
                out.line_to(x, y);
            }
            Segment::CubeTo { c1, c2, to, .. } => {
                let ((x0, y0), (x1, y1), (x2, y2)) = (ap(c1), ap(c2), ap(to));
                out.cube_to(x0, y0, x1, y1, x2, y2);
            }
            Segment::Close => out.close(),
        }
    }
    out
}

impl<'d, 'o> Interpreter<'d, 'o> {
    /// `base` maps the default user space of the page to device space.
    pub fn new(
        dev: &'d mut dyn Device,
        res: Option<Arc<dyn Resources>>,
        base: Matrix,
        opts: Options<'o>,
    ) -> Self {
        Interpreter {
            dev,
            res,
            max_ops: opts.max_ops,
            text_sink: opts.text_sink,
            graphics_sink: opts.graphics_sink,
            base,
            stack: Vec::new(),
            gs: GState::new(base),
            path: Path::new(),
            pending_clip: None,
            cur_user: (0.0, 0.0),
            marked: MarkedContent::default(),
            more_text_left: MORE_TEXT_BUDGET,
            more_text_logged: false,
        }
    }

    /// Interprets a content stream. A malformed stream is not an error: the
    /// interpreter logs, and stops or skips. An `/ActualText` sequence that
    /// is not closed ends with the stream.
    pub fn run(&mut self, content: &[u8]) {
        self.run_depth(content, 0);
        let rest = self.marked.finish();
        self.send_text(rest);
    }

    fn send_text(&mut self, glyphs: Vec<TextGlyph>) {
        if let Some(sink) = self.text_sink.as_mut() {
            for g in glyphs {
                sink(g);
            }
        }
    }

    /// `BMC` and `BDC`: the `/ActualText` of the property list (inline, or
    /// named in `/Properties`). The property list is read only when the
    /// sequence can start a span.
    fn begin_marked(&mut self, operands: &[Object], with_props: bool) {
        if !with_props || !self.marked.can_open_span() {
            self.marked.begin(None);
            return;
        }
        match operands.get(1) {
            Some(Object::Dict(d)) => match d.get("ActualText") {
                Some(Object::String(s)) => self.marked.begin(Some(s)),
                _ => self.marked.begin(None),
            },
            Some(Object::Name(n)) => {
                let actual = self
                    .res
                    .as_ref()
                    .and_then(|r| r.actual_text(&n.to_string()));
                self.marked.begin(actual.as_deref());
            }
            _ => self.marked.begin(None),
        }
    }

    fn run_depth(&mut self, content: &[u8], depth: usize) {
        if depth > MAX_FORM_DEPTH {
            tracing::warn!("content: form XObject nesting too deep ({depth}), skipping");
            return;
        }
        let mut scanner = ContentScanner::new(content);
        let mut operands: Vec<Object> = Vec::new();
        let mut ops = 0usize;
        loop {
            let op = match scanner.next_item() {
                Err(e) => {
                    tracing::warn!("content: tokenizer stopped: {}", ErrorChain(&e));
                    return;
                }
                Ok(None) => return,
                Ok(Some(ContentItem::Operand(obj))) => {
                    operands.push(obj);
                    if operands.len() > MAX_OPERANDS {
                        operands.remove(0);
                    }
                    continue;
                }
                Ok(Some(ContentItem::Operator(op))) => op,
            };
            ops += 1;
            if let Some(max) = self.max_ops.filter(|&max| ops > max) {
                tracing::warn!("content: operator cap ({max}) reached, stopping");
                return;
            }
            if op == "BI" {
                self.inline_image(&mut scanner);
            } else {
                self.execute(&op, &operands, depth);
            }
            operands.clear();
        }
    }

    fn execute(&mut self, op: &str, operands: &[Object], depth: usize) {
        let n0 = || num(operands, 0);
        match op {
            // Graphics state.
            "q" => {
                self.stack.push(self.gs.clone());
                self.dev.save();
            }
            "Q" => {
                if let Some(gs) = self.stack.pop() {
                    self.gs = gs;
                    self.dev.restore();
                }
            }
            "cm" => {
                if let Some(m) = matrix_from_operands(operands) {
                    self.gs.ctm = m.then(self.gs.ctm);
                }
            }
            "w" => self.gs.line_width = n0(),
            "J" => {
                self.gs.line_cap = match int_num(operands, 0) {
                    1 => LineCap::Round,
                    2 => LineCap::Square,
                    _ => LineCap::Butt,
                }
            }
            "j" => {
                self.gs.line_join = match int_num(operands, 0) {
                    1 => LineJoin::Round,
                    2 => LineJoin::Bevel,
                    _ => LineJoin::Miter,
                }
            }
            "M" => self.gs.miter_limit = n0(),
            "d" => self.set_dash(operands),
            "gs" => self.apply_ext_gstate(operands),

            // Path construction.
            "m" => self.move_to(n0(), num(operands, 1)),
            "l" => self.line_to(n0(), num(operands, 1)),
            "c" => {
                let [x1, y1, x2, y2, x3, y3] = std::array::from_fn(|i| num(operands, i));
                self.append_cubic(x1, y1, x2, y2, x3, y3);
            }
            "v" => {
                let (x1, y1) = self.cur_user;
                self.append_cubic(
                    x1,
                    y1,
                    n0(),
                    num(operands, 1),
                    num(operands, 2),
                    num(operands, 3),
                );
            }
            "y" => {
                let (x3, y3) = (num(operands, 2), num(operands, 3));
                self.append_cubic(n0(), num(operands, 1), x3, y3, x3, y3);
            }
            "re" => {
                let (x, y, w, h) = (n0(), num(operands, 1), num(operands, 2), num(operands, 3));
                self.move_to(x, y);
                self.line_to(x + w, y);
                self.line_to(x + w, y + h);
                self.line_to(x, y + h);
                self.path.close();
                self.cur_user = (x, y);
            }
            "h" => self.path.close(),

            // Path painting.
            "S" => {
                self.stroke_path();
                self.end_path();
            }
            "s" => {
                self.path.close();
                self.stroke_path();
                self.end_path();
            }
            "f" | "F" | "f*" => {
                self.fill_path(rule_for(op));
                self.end_path();
            }
            "B" | "B*" => {
                self.fill_path(rule_for(op));
                self.stroke_path();
                self.end_path();
            }
            "b" | "b*" => {
                self.path.close();
                self.fill_path(rule_for(op));
                self.stroke_path();
                self.end_path();
            }
            "n" => self.end_path(),
            "W" => self.pending_clip = Some(FillRule::NonZero),
            "W*" => self.pending_clip = Some(FillRule::EvenOdd),

            // Colour.
            "g" => self.set_fill(ColorSpace::DeviceGray, &nums::<1>(operands)),
            "G" => self.set_stroke(ColorSpace::DeviceGray, &nums::<1>(operands)),
            "rg" => self.set_fill(ColorSpace::DeviceRgb, &nums::<3>(operands)),
            "RG" => self.set_stroke(ColorSpace::DeviceRgb, &nums::<3>(operands)),
            "k" => self.set_fill(ColorSpace::DeviceCmyk, &nums::<4>(operands)),
            "K" => self.set_stroke(ColorSpace::DeviceCmyk, &nums::<4>(operands)),
            "cs" => {
                let name = name_operand(operands);
                self.gs.fill_cs = color_space_by_name(&name);
                self.gs.fill_tint = self.tint_transform(&name);
                self.gs.fill_shading = None;
            }
            "CS" => {
                let name = name_operand(operands);
                self.gs.stroke_cs = color_space_by_name(&name);
                self.gs.stroke_tint = self.tint_transform(&name);
            }
            "sc" | "scn" => self.set_fill_color_n(operands),
            "SC" | "SCN" => {
                self.gs.stroke = resolve_color_n(
                    self.gs.stroke_cs,
                    self.gs.stroke_tint.as_deref(),
                    &numeric_operands(operands),
                );
            }

            // Text.
            "BT" => {
                self.gs.text.matrix = Matrix::IDENTITY;
                self.gs.text.line_matrix = Matrix::IDENTITY;
            }
            "ET" => {}
            "Tc" => self.gs.text.char_spacing = n0(),
            "Tw" => self.gs.text.word_spacing = n0(),
            "Tz" => self.gs.text.h_scale = n0() / 100.0,
            "TL" => self.gs.text.leading = n0(),
            "Ts" => self.gs.text.rise = n0(),
            "Tr" => self.gs.text.render_mode = int_num(operands, 0),
            "Tf" => self.set_font(operands),
            "Td" => self.text_move(n0(), num(operands, 1)),
            "TD" => {
                self.gs.text.leading = -num(operands, 1);
                self.text_move(n0(), num(operands, 1));
            }
            "Tm" => {
                if let Some(m) = matrix_from_operands(operands) {
                    self.gs.text.matrix = m;
                    self.gs.text.line_matrix = m;
                }
            }
            "T*" => self.text_next_line(),
            "Tj" => self.show_text(str_operand(operands)),
            "'" => {
                self.text_next_line();
                self.show_text(str_operand(operands));
            }
            "\"" => {
                self.gs.text.word_spacing = n0();
                self.gs.text.char_spacing = num(operands, 1);
                self.text_next_line();
                self.show_text(str_operand(operands));
            }
            "TJ" => self.show_text_array(operands),

            // Marked content.
            "BMC" => self.begin_marked(operands, false),
            "BDC" => self.begin_marked(operands, true),
            "EMC" => {
                let text = self.marked.end();
                self.send_text(text);
            }
            "MP" | "DP" => {}

            "sh" => self.paint_shading(operands),
            "Do" => self.do_xobject(operands, depth),
            _ => tracing::warn!("content: unsupported operator {op:?}"),
        }
    }

    // --- Graphics state ---

    fn set_dash(&mut self, operands: &[Object]) {
        self.gs.dash_array.clear();
        self.gs.dash_phase = 0.0;
        if operands.len() < 2 {
            return;
        }
        if let Object::Array(arr) = &operands[0] {
            self.gs.dash_array.extend(arr.iter().filter_map(number));
        }
        self.gs.dash_phase = num(operands, 1);
    }

    fn apply_ext_gstate(&mut self, operands: &[Object]) {
        let name = name_operand(operands);
        let Some(res) = self.res.as_ref().filter(|_| !name.is_empty()) else {
            return;
        };
        let Some(params) = res.ext_gstate(&name) else {
            tracing::warn!("content: /ExtGState {name:?} not found");
            return;
        };
        if let Some(a) = params.fill_alpha {
            self.gs.fill_alpha = a;
        }
        if let Some(a) = params.stroke_alpha {
            self.gs.stroke_alpha = a;
        }
        if let Some(name) = &params.blend_mode {
            self.gs.blend = Blend::from_name(name);
        }
        if let Some(mask) = params.soft_mask {
            self.gs.soft_mask = Some(mask);
            self.gs.soft_mask_ctm = self.gs.ctm;
        } else if params.explicit_none {
            self.gs.soft_mask = None;
        }
        if params.has_unsupported {
            tracing::warn!("content: /ExtGState (gs) not fully applied: soft mask unresolvable");
        }
    }

    // --- Paths ---

    fn move_to(&mut self, x: f64, y: f64) {
        self.cur_user = (x, y);
        let (dx, dy) = self.gs.ctm.apply(x, y);
        self.path.move_to(dx, dy);
    }

    fn line_to(&mut self, x: f64, y: f64) {
        self.cur_user = (x, y);
        let (dx, dy) = self.gs.ctm.apply(x, y);
        self.path.line_to(dx, dy);
    }

    fn append_cubic(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, x3: f64, y3: f64) {
        let m = self.gs.ctm;
        let ((d1x, d1y), (d2x, d2y), (d3x, d3y)) =
            (m.apply(x1, y1), m.apply(x2, y2), m.apply(x3, y3));
        self.path.cube_to(d1x, d1y, d2x, d2y, d3x, d3y);
        self.cur_user = (x3, y3);
    }

    fn fill_path(&mut self, rule: FillRule) {
        if self.path.is_empty() {
            return;
        }
        if let Some((shader, ctm)) = self.gs.fill_shading.clone() {
            // A pattern fill: clip to the path and paint the shading.
            self.with_soft_mask(|it| {
                it.dev.save();
                it.dev.push_clip(&it.path, rule);
                it.dev.fill_shading(&*shader, ctm, it.gs.blend.mode);
                it.dev.restore();
            });
        } else {
            self.with_soft_mask(|it| {
                let paint = FillPaint {
                    color: with_alpha(it.gs.fill, it.gs.fill_alpha),
                    rule,
                    blend: it.gs.blend.mode,
                };
                it.dev.fill(&it.path, &paint);
            });
        }
        // A pattern fill is a fill of the path also.
        if let Some(sink) = self.graphics_sink.as_mut() {
            sink(VectorOp {
                kind: VectorKind::Fill,
                path: self.path.clone(),
                stroke_width: 0.0,
            });
        }
    }

    /// The stroke parameters in device space. A width of zero is the
    /// thinnest line (1 device pixel).
    fn stroke_paint(&self) -> StrokePaint {
        let scale = self.gs.ctm.scale_factor();
        let width = self.gs.line_width * scale;
        StrokePaint {
            color: with_alpha(self.gs.stroke, self.gs.stroke_alpha),
            width: if width <= 0.0 { 1.0 } else { width },
            cap: self.gs.line_cap,
            join: self.gs.line_join,
            miter_limit: self.gs.miter_limit,
            dash_array: self.gs.dash_array.iter().map(|v| v * scale).collect(),
            dash_phase: self.gs.dash_phase * scale,
            blend: self.gs.blend.mode,
        }
    }

    fn stroke_path(&mut self) {
        if self.path.is_empty() {
            return;
        }
        let paint = self.stroke_paint();
        self.with_soft_mask(|it| it.dev.stroke(&it.path, &paint));
        if let Some(sink) = self.graphics_sink.as_mut() {
            sink(VectorOp {
                kind: VectorKind::Stroke,
                path: self.path.clone(),
                stroke_width: paint.width,
            });
        }
    }

    /// Ends the path: applies a pending clip, then clears the path.
    fn end_path(&mut self) {
        if let Some(rule) = self.pending_clip.take() {
            if !self.path.is_empty() {
                self.dev.push_clip(&self.path, rule);
            }
        }
        self.path.reset();
    }

    // --- Colour ---

    fn set_fill(&mut self, cs: ColorSpace, comps: &[f64]) {
        self.gs.fill_cs = cs;
        self.gs.fill_shading = None;
        self.gs.fill = color_from_components(cs, comps);
    }

    fn set_stroke(&mut self, cs: ColorSpace, comps: &[f64]) {
        self.gs.stroke_cs = cs;
        self.gs.stroke = color_from_components(cs, comps);
    }

    /// The tint transform of a named space. A device or pattern space has
    /// none.
    fn tint_transform(&self, name: &str) -> Option<Arc<TintTransform>> {
        let res = self.res.as_ref().filter(|_| !name.is_empty())?;
        if color_space_by_name(name) != ColorSpace::Other {
            return None;
        }
        res.color_space(name)
    }

    fn set_fill_color_n(&mut self, operands: &[Object]) {
        self.gs.fill_shading = None;
        if self.gs.fill_cs != ColorSpace::Pattern {
            self.gs.fill = resolve_color_n(
                self.gs.fill_cs,
                self.gs.fill_tint.as_deref(),
                &numeric_operands(operands),
            );
            return;
        }
        let name = name_operand(operands);
        let Some(res) = self.res.as_ref().filter(|_| !name.is_empty()) else {
            return;
        };
        match res.pattern(&name) {
            Some((shader, m)) => self.gs.fill_shading = Some((shader, m.then(self.base))),
            None => tracing::warn!("content: pattern {name:?} unsupported or not found"),
        }
    }

    fn paint_shading(&mut self, operands: &[Object]) {
        let name = name_operand(operands);
        let Some(res) = self.res.as_ref().filter(|_| !name.is_empty()) else {
            return;
        };
        let Some(shader) = res.shading(&name) else {
            tracing::warn!("content: shading {name:?} unsupported or not found");
            return;
        };
        self.with_soft_mask(|it| it.dev.fill_shading(&*shader, it.gs.ctm, it.gs.blend.mode));
    }

    // --- Soft masks ---

    /// Runs `paint`. With a soft mask it runs in an isolated group that the
    /// mask then modulates.
    fn with_soft_mask(&mut self, paint: impl FnOnce(&mut Self)) {
        let Some(mask) = self.gs.soft_mask.take() else {
            paint(self);
            return;
        };
        let group_mask = self.render_soft_mask(&mask, self.gs.soft_mask_ctm);
        self.dev.save();
        self.dev
            .begin_group(1.0, self.gs.blend.mode, None, group_mask.as_ref());
        // The mask is off while the content paints: a nested paint call must
        // not mask a second time.
        paint(self);
        self.gs.soft_mask = Some(mask);
        self.dev.end_group();
        self.dev.restore();
    }

    /// Renders the mask form to a coverage mask of the device size. `None`
    /// if the device cannot rasterize; the group then composites with no
    /// mask.
    fn render_soft_mask(&mut self, mask: &SoftMask, ctm: Matrix) -> Option<GroupMask> {
        let (w, h) = self.dev.size();
        if w == 0 || h == 0 {
            return None;
        }
        let form_ctm = mask.matrix.then(ctm);
        let (base, max_ops) = (self.base, self.max_ops);
        self.dev
            .build_luminance_mask((w, h), mask.alpha_only, &mut |scratch| {
                let opts = Options {
                    max_ops,
                    text_sink: None,
                    graphics_sink: None,
                };
                let mut sub = Interpreter::new(scratch, mask.resources.clone(), base, opts);
                sub.gs.ctm = form_ctm;
                if let Some(bbox) = &mask.bbox {
                    sub.clip_form_bbox(bbox);
                }
                sub.run_depth(&mask.content, 0);
            })
    }

    // --- Text ---

    fn set_font(&mut self, operands: &[Object]) {
        let name = name_operand(operands);
        self.gs.text.font_size = operands
            .len()
            .checked_sub(1)
            .map_or(0.0, |i| num(operands, i));
        self.gs.text.font = None;
        let Some(res) = self.res.as_ref().filter(|_| !name.is_empty()) else {
            return;
        };
        match res.font(&name) {
            Some(font) => self.gs.text.font = Some(font),
            None => tracing::warn!("content: font {name:?} not found"),
        }
    }

    fn text_move(&mut self, tx: f64, ty: f64) {
        self.gs.text.line_matrix = Matrix::translate(tx, ty).then(self.gs.text.line_matrix);
        self.gs.text.matrix = self.gs.text.line_matrix;
    }

    fn text_next_line(&mut self) {
        self.text_move(0.0, -self.gs.text.leading);
    }

    fn advance_text(&mut self, tx: f64) {
        self.gs.text.matrix = Matrix::translate(tx, 0.0).then(self.gs.text.matrix);
    }

    fn show_text(&mut self, s: Option<&[u8]>) {
        if let Some(s) = s {
            self.draw_glyphs(s);
        }
    }

    /// `TJ`: strings, and numbers that move the pen (in thousandths of the
    /// font size, to the left).
    fn show_text_array(&mut self, operands: &[Object]) {
        let arr = operands.iter().rev().find_map(|o| match o {
            Object::Array(a) => Some(a),
            _ => None,
        });
        for e in arr.into_iter().flat_map(|a| a.iter()) {
            match e {
                Object::String(s) => self.draw_glyphs(s),
                Object::Integer(_) | Object::Real(_) => {
                    let adjust = number(e).unwrap_or(0.0);
                    self.advance_text(
                        -adjust / 1000.0 * self.gs.text.font_size * self.gs.text.h_scale,
                    );
                }
                _ => {}
            }
        }
    }

    fn draw_glyphs(&mut self, s: &[u8]) {
        let Some(font) = self.gs.text.font.clone() else {
            // No font: advance half an em for each byte.
            let ts = &self.gs.text;
            self.advance_text(s.len() as f64 * 0.5 * ts.font_size * ts.h_scale);
            return;
        };
        let glyphs = font.decode_string(s);
        let show = |it: &mut Self| {
            for g in &glyphs {
                it.draw_glyph(g);
                let ts = &it.gs.text;
                let mut advance = g.width * ts.font_size + ts.char_spacing;
                if g.is_space {
                    advance += ts.word_spacing;
                }
                it.advance_text(advance * ts.h_scale);
            }
        };
        // Glyphs are painted under the soft mask as each other paint is (ISO
        // 32000-1 11.6.5). The string is one group, so the mask is rendered
        // one time for each string, not for each glyph.
        let paints = matches!(self.gs.text.render_mode, 0..=2 | 4..=6)
            && glyphs.iter().any(|g| g.outline.is_some());
        if paints {
            self.with_soft_mask(show);
        } else {
            show(self);
        }
    }

    /// The text rendering matrix: glyph space (em) to device space.
    fn rendering_matrix(&self) -> Matrix {
        let ts = &self.gs.text;
        let glyph = Matrix {
            a: ts.font_size * ts.h_scale,
            b: 0.0,
            c: 0.0,
            d: ts.font_size,
            e: 0.0,
            f: ts.rise,
        };
        glyph.then(ts.matrix).then(self.gs.ctm)
    }

    fn draw_glyph(&mut self, g: &Glyph) {
        if self.text_sink.is_some() {
            self.emit_text_glyph(g);
        }
        let mode = self.gs.text.render_mode;
        let Some(outline) = g.outline.as_ref().filter(|_| mode != 3) else {
            return;
        };
        let (fill, stroke) = (matches!(mode, 0 | 2 | 4 | 6), matches!(mode, 1 | 2 | 5 | 6));
        if !fill && !stroke {
            return; // mode 7 (clip only) paints nothing
        }
        let out = transform_outline(outline, self.rendering_matrix());
        if fill {
            self.dev.fill_glyph(
                &out,
                with_alpha(self.gs.fill, self.gs.fill_alpha),
                self.gs.blend.mode,
            );
        }
        if stroke {
            let paint = self.stroke_paint();
            self.dev.stroke(&out, &paint);
        }
    }

    fn emit_text_glyph(&mut self, g: &Glyph) {
        let trm = self.rendering_matrix();
        let (ox, oy) = trm.apply(0.0, 0.0);
        let (sx, sy) = trm.apply(0.0, 1.0);
        let (ax, ay) = trm.apply(g.width, 0.0);
        let font = self.gs.text.font.as_ref();
        let font_id = font.map_or(0, |f| Arc::as_ptr(f) as *const () as usize);
        let style = font.map(|f| f.style()).unwrap_or_default();
        // A producer makes bold of a regular font with fill and stroke
        // (render mode 2, or 6 with the clip), and italic with a text
        // matrix that slants the glyphs: the vertical of the glyph leans to
        // the right of the perpendicular of its baseline.
        let synthetic_bold = matches!(self.gs.text.render_mode, 2 | 6);
        let (bx, by) = trm.apply(1.0, 0.0);
        let (base, up) = ((bx - ox, by - oy), (sx - ox, sy - oy));
        let along = base.0 * up.0 + base.1 * up.1;
        let across = (base.0 * up.1 - base.1 * up.0).abs();
        let slanted = across > 0.0 && along / across > SYNTHETIC_SLANT;
        let glyph = TextGlyph {
            rune: g.rune,
            x: ox,
            y: oy,
            size_pt: (sx - ox).hypot(sy - oy),
            advance: (ax - ox).hypot(ay - oy),
            is_space: g.is_space,
            font_id,
            bold: style.bold || synthetic_bold,
            italic: style.italic || slanted,
            rotation: quarter_turn(base.0, base.1),
        };
        // A glyph of more than one character (a ligature, an emoji
        // sequence) gives each of them, in its extent along its baseline,
        // within the budget of the content stream.
        let more = g.more_runes.len();
        if more == 0 {
            self.give_text(glyph);
            return;
        }
        if more > self.more_text_left {
            if !std::mem::replace(&mut self.more_text_logged, true) {
                tracing::warn!(
                    "content: the glyphs of more than one character pass {MORE_TEXT_BUDGET} characters, the glyphs after it give their first character"
                );
            }
            self.more_text_left = 0;
            self.give_text(glyph);
            return;
        }
        self.more_text_left -= more;
        let text: Vec<char> = std::iter::once(g.rune)
            .chain(g.more_runes.iter().copied())
            .map(|r| char::from_u32(r).unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect();
        let from = (glyph.x, glyph.y);
        for glyph in share_extent(&glyph, from, (ax - ox, ay - oy), &text) {
            self.give_text(glyph);
        }
    }

    /// Gives a text glyph to the open `/ActualText` span, or to the sink.
    fn give_text(&mut self, glyph: TextGlyph) {
        if let Some(glyph) = self.marked.take(glyph) {
            if let Some(sink) = self.text_sink.as_mut() {
                sink(glyph);
            }
        }
    }

    // --- XObjects ---

    fn do_xobject(&mut self, operands: &[Object], depth: usize) {
        let name = name_operand(operands);
        let Some(res) = self.res.clone().filter(|_| !name.is_empty()) else {
            return;
        };
        if let Some(img) = res.image(&name, self.gs.fill) {
            self.with_soft_mask(|it| {
                it.dev
                    .draw_image(&img, it.gs.ctm, it.gs.fill_alpha, it.gs.blend.mode)
            });
        } else if let Some(form) = res.form(&name) {
            self.run_form(&form, depth);
        } else {
            tracing::warn!("content: XObject {name:?} not found");
        }
    }

    /// Runs a form. A transparency group with an alpha below 1 or a blend
    /// mode, and each form under a soft mask, runs in an isolated group.
    fn run_form(&mut self, form: &Form, depth: usize) {
        let group_alpha = form.is_group && (self.gs.fill_alpha < 1.0 || self.gs.blend.named);
        if !group_alpha && self.gs.soft_mask.is_none() {
            self.run_form_content(form, depth);
            return;
        }
        let mask = self.gs.soft_mask.take();
        let group_mask = mask
            .as_ref()
            .and_then(|m| self.render_soft_mask(m, self.gs.soft_mask_ctm));
        let saved = (self.gs.fill_alpha, self.gs.stroke_alpha, self.gs.blend);
        let alpha = if group_alpha { saved.0 } else { 1.0 };
        self.dev.save();
        self.dev
            .begin_group(alpha, saved.2.mode, None, group_mask.as_ref());
        if group_alpha {
            // The group gets the alpha and the blend mode one time, when it
            // composites.
            (self.gs.fill_alpha, self.gs.stroke_alpha, self.gs.blend) = (1.0, 1.0, Blend::NORMAL);
        }
        self.run_form_content(form, depth);
        (self.gs.fill_alpha, self.gs.stroke_alpha, self.gs.blend) = saved;
        self.gs.soft_mask = mask;
        self.dev.end_group();
        self.dev.restore();
    }

    fn run_form_content(&mut self, form: &Form, depth: usize) {
        let saved = self.gs.clone();
        let saved_res = self.res.clone();
        self.dev.save();
        self.gs.ctm = form.matrix.then(self.gs.ctm);
        if let Some(bbox) = &form.bbox {
            self.clip_form_bbox(bbox);
        }
        self.res = form.resources.clone();
        let caller_floor = self.marked.enter_form();
        self.run_depth(&form.content, depth + 1);
        let rest = self.marked.leave_form(caller_floor);
        self.send_text(rest);
        self.res = saved_res;
        self.gs = saved;
        self.dev.restore();
    }

    /// Clips to the `/BBox` of a form, through the CTM.
    fn clip_form_bbox(&mut self, bbox: &[f64; 4]) {
        let corners = [
            (bbox[0], bbox[1]),
            (bbox[2], bbox[1]),
            (bbox[2], bbox[3]),
            (bbox[0], bbox[3]),
        ];
        let mut path = Path::new();
        for (i, (cx, cy)) in corners.into_iter().enumerate() {
            let (x, y) = self.gs.ctm.apply(cx, cy);
            if i == 0 {
                path.move_to(x, y);
            } else {
                path.line_to(x, y);
            }
        }
        path.close();
        self.dev.push_clip(&path, FillRule::NonZero);
    }

    fn inline_image(&mut self, scanner: &mut ContentScanner<'_>) {
        let (dict, data) = match scanner.read_inline_image() {
            Ok(image) => image,
            Err(e) => {
                tracing::warn!("content: inline image: {}", ErrorChain(&e));
                return;
            }
        };
        let Some(res) = self.res.clone() else { return };
        match res.inline_image(&dict, data, self.gs.fill) {
            Some(img) => {
                self.with_soft_mask(|it| {
                    it.dev
                        .draw_image(&img, it.gs.ctm, it.gs.fill_alpha, it.gs.blend.mode)
                });
            }
            None => tracing::warn!("content: inline image not decoded"),
        }
    }
}
