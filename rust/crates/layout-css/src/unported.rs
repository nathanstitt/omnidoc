//! The formatting contexts that are not ported yet. Each lays out its
//! children as blocks and records the feature in `Engine::unported`.

use crate::boxtree::BoxNode;
use crate::engine::{Engine, Interior, PosCbOwner, PositionedContext};
use crate::floats::FloatContext;

impl<'a> Engine<'a> {
    pub(crate) fn layout_table(
        &mut self,
        b: &'a BoxNode,
        content_w: f64,
        content_x: f64,
        band: f64,
        fc: &mut FloatContext,
    ) -> Interior {
        self.mark_unported("table");
        let mut pos_ctx = PositionedContext::default();
        self.layout_block_children(
            b,
            content_w,
            content_x,
            band,
            fc,
            &mut pos_ctx,
            PosCbOwner::PAGE,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn layout_flex(
        &mut self,
        b: &'a BoxNode,
        content_w: f64,
        content_x: f64,
        band: f64,
        fc: &mut FloatContext,
        pos_ctx: &mut PositionedContext<'a>,
        pos_cb: PosCbOwner<'a>,
    ) -> Interior {
        self.mark_unported("flex");
        self.layout_block_children(b, content_w, content_x, band, fc, pos_ctx, pos_cb)
    }

    pub(crate) fn layout_grid(
        &mut self,
        b: &'a BoxNode,
        content_w: f64,
        content_x: f64,
        band: f64,
        fc: &mut FloatContext,
    ) -> Interior {
        self.mark_unported("grid");
        let mut pos_ctx = PositionedContext::default();
        self.layout_block_children(
            b,
            content_w,
            content_x,
            band,
            fc,
            &mut pos_ctx,
            PosCbOwner::PAGE,
        )
    }
}
