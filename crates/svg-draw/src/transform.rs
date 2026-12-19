//! A device that draws on another device through a matrix. The content of
//! a filter is drawn in the pixel space of the filter with it.

use omnidoc_render::{
    BlendMode, Device, FillPaint, FillRule, GlyphImage, GlyphImageKey, GlyphRef, GroupMask,
    MaskPath, Matrix, Path, Pixmap, Rgba8, Shader, StrokePaint,
};

pub(crate) struct TransformDevice<'d> {
    pub inner: &'d mut dyn Device,
    pub m: Matrix,
}

impl Device for TransformDevice<'_> {
    fn size(&self) -> (u32, u32) {
        self.inner.size()
    }

    fn fill(&mut self, path: &Path, paint: &FillPaint) {
        self.inner.fill(&path.transform(self.m), paint);
    }

    fn stroke(&mut self, path: &Path, paint: &StrokePaint) {
        let sf = self.m.scale_factor();
        let path = path.transform(self.m);
        if sf > 0.0 && sf != 1.0 {
            let mut paint = paint.clone();
            paint.width *= sf;
            paint.dash_phase *= sf;
            for d in &mut paint.dash_array {
                *d *= sf;
            }
            self.inner.stroke(&path, &paint);
        } else {
            self.inner.stroke(&path, paint);
        }
    }

    fn draw_image(&mut self, img: &Pixmap, ctm: Matrix, alpha: f64, blend: BlendMode) {
        self.inner.draw_image(img, ctm.then(self.m), alpha, blend);
    }

    fn fill_glyph(&mut self, outline: &Path, color: Rgba8, blend: BlendMode) {
        self.inner
            .fill_glyph(&outline.transform(self.m), color, blend);
    }

    fn draw_glyph(&mut self, g: &GlyphRef<'_>) {
        self.inner.draw_glyph(&GlyphRef {
            transform: g.transform.then(self.m),
            ..*g
        });
    }

    fn draw_hidden_glyph(&mut self, g: &GlyphRef<'_>) {
        self.inner.draw_hidden_glyph(&GlyphRef {
            transform: g.transform.then(self.m),
            ..*g
        });
    }

    fn draw_glyph_image(
        &mut self,
        key: GlyphImageKey,
        place: Matrix,
        decode: &mut dyn FnMut() -> Option<GlyphImage>,
    ) -> bool {
        self.inner.draw_glyph_image(key, place.then(self.m), decode)
    }

    fn fill_shading(&mut self, shader: &dyn Shader, ctm: Matrix, blend: BlendMode) {
        self.inner.fill_shading(shader, ctm.then(self.m), blend);
    }

    fn push_clip(&mut self, path: &Path, rule: FillRule) {
        self.inner.push_clip(&path.transform(self.m), rule);
    }

    fn begin_group(
        &mut self,
        alpha: f64,
        blend: BlendMode,
        clip_mask: Option<&GroupMask>,
        soft_mask: Option<&GroupMask>,
    ) {
        self.inner.begin_group(alpha, blend, clip_mask, soft_mask);
    }

    fn end_group(&mut self) {
        self.inner.end_group();
    }

    fn save(&mut self) {
        self.inner.save();
    }

    fn restore(&mut self) {
        self.inner.restore();
    }

    fn build_clip_mask(&mut self, paths: &[MaskPath<'_>]) -> GroupMask {
        let moved: Vec<Path> = paths.iter().map(|p| p.path.transform(self.m)).collect();
        let moved: Vec<MaskPath<'_>> = moved
            .iter()
            .zip(paths)
            .map(|(path, p)| MaskPath { path, rule: p.rule })
            .collect();
        self.inner.build_clip_mask(&moved)
    }

    fn build_luminance_mask(
        &mut self,
        size: (u32, u32),
        alpha_only: bool,
        paint: &mut dyn FnMut(&mut dyn Device),
    ) -> Option<GroupMask> {
        let m = self.m;
        self.inner
            .build_luminance_mask(size, alpha_only, &mut |scratch: &mut dyn Device| {
                paint(&mut TransformDevice { inner: scratch, m });
            })
    }

    fn render_offscreen(
        &mut self,
        size: (u32, u32),
        paint: &mut dyn FnMut(&mut dyn Device),
    ) -> Option<Pixmap> {
        let m = self.m;
        self.inner
            .render_offscreen(size, &mut |scratch: &mut dyn Device| {
                paint(&mut TransformDevice { inner: scratch, m });
            })
    }
}
