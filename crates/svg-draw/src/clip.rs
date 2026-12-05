//! The mask of a clip path. Port of Go `clip.go`.

use std::sync::Arc;

use omnidoc_render::{AlphaMask, Device, GroupMask, IRect, MaskPath, Matrix, Rect};
use omnidoc_svg::scene::{ClipPath, Units};

use crate::Renderer;

/// The bounding box of the element that a clip path, a mask or a filter
/// applies to, in the user space of the element. `None` (the function or
/// its result): no box.
pub(crate) type Bounds<'a> = Option<&'a dyn Fn() -> Option<Rect>>;

impl Renderer {
    /// The mask of a clip path for an element with the matrix `m`: the
    /// union of its children, each cut by its own `clip-path`, and all cut
    /// by the `clip-path` of the clip path.
    pub(crate) fn build_clip_mask(
        &self,
        dev: &mut dyn Device,
        cp: &ClipPath,
        m: Matrix,
        target: Bounds<'_>,
    ) -> GroupMask {
        let cp_m = units_matrix(cp.units, target).then(cp.m).then(m);
        let mut flat = Vec::new();
        let mut nested: Vec<GroupMask> = Vec::new();
        for kid in &cp.kids {
            let kid_m = kid.m.then(cp_m);
            let dp = match (&kid.text, &kid.path) {
                (Some(text), _) => self.text_clip_path(text, kid_m),
                (None, Some(path)) if !path.is_empty() => Some(path.transform(kid_m)),
                _ => None,
            };
            let Some(dp) = dp.filter(|dp| !dp.is_empty()) else {
                continue;
            };
            match &kid.clip {
                None => flat.push((dp, kid.rule)),
                Some(own) => {
                    let child = dev.build_clip_mask(&[MaskPath {
                        path: &dp,
                        rule: kid.rule,
                    }]);
                    let own = self.build_clip_mask(dev, own, kid_m, None);
                    nested.push(intersect_masks(&child, &own));
                }
            }
        }
        let paths: Vec<MaskPath<'_>> = flat
            .iter()
            .map(|(path, rule)| MaskPath { path, rule: *rule })
            .collect();
        let mut mask = dev.build_clip_mask(&paths);
        for n in &nested {
            mask = union_masks(&mask, n);
        }
        if let Some(own) = &cp.clip {
            let own = self.build_clip_mask(dev, own, m, target);
            mask = intersect_masks(&mask, &own);
        }
        mask
    }
}

/// From the unit square to the bounding box, for content in
/// `objectBoundingBox` units. The identity for user space, and for a box
/// with no area.
pub(crate) fn units_matrix(units: Units, target: Bounds<'_>) -> Matrix {
    let (Units::ObjectBoundingBox, Some(target)) = (units, target) else {
        return Matrix::IDENTITY;
    };
    let Some(b) = target() else {
        return Matrix::IDENTITY;
    };
    let (w, h) = (b.max_x - b.min_x, b.max_y - b.min_y);
    if w == 0.0 || h == 0.0 {
        return Matrix::IDENTITY;
    }
    Matrix::scale(w, h).then(Matrix::translate(b.min_x, b.min_y))
}

/// The union of two rectangles; an empty one is ignored.
fn union_rect(a: IRect, b: IRect) -> IRect {
    if a.is_empty() {
        return b;
    }
    if b.is_empty() {
        return a;
    }
    IRect {
        min_x: a.min_x.min(b.min_x),
        min_y: a.min_y.min(b.min_y),
        max_x: a.max_x.max(b.max_x),
        max_y: a.max_y.max(b.max_y),
    }
}

fn combine(a: &GroupMask, b: &GroupMask, pick: impl Fn(u8, u8) -> u8) -> GroupMask {
    let rect = union_rect(a.rect, b.rect);
    let mut out = AlphaMask::new(rect);
    let mut i = 0;
    for y in rect.min_y..rect.max_y {
        for x in rect.min_x..rect.max_x {
            out.data[i] = pick(a.alpha_at(x, y), b.alpha_at(x, y));
            i += 1;
        }
    }
    Arc::new(out)
}

/// The intersection of two clip regions: the smaller coverage at each
/// pixel.
fn intersect_masks(a: &GroupMask, b: &GroupMask) -> GroupMask {
    combine(a, b, u8::min)
}

/// The union of two clip regions: the larger coverage at each pixel.
fn union_masks(a: &GroupMask, b: &GroupMask) -> GroupMask {
    combine(a, b, u8::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mask(rect: IRect, value: u8) -> GroupMask {
        let mut m = AlphaMask::new(rect);
        m.data.fill(value);
        Arc::new(m)
    }

    fn rect(min_x: i32, min_y: i32, max_x: i32, max_y: i32) -> IRect {
        IRect {
            min_x,
            min_y,
            max_x,
            max_y,
        }
    }

    // Go TestCombineClipRegions and TestUnionMasks: the result has the
    // union of the two rectangles; the intersection has the smaller
    // coverage (0 where one mask has no pixel), the union the larger.
    #[test]
    fn combine_masks() {
        let a = mask(rect(0, 0, 4, 2), 200);
        let b = mask(rect(2, 1, 6, 3), 100);
        let i = intersect_masks(&a, &b);
        assert_eq!(i.rect, rect(0, 0, 6, 3));
        assert_eq!(
            (i.alpha_at(1, 1), i.alpha_at(3, 1), i.alpha_at(5, 2)),
            (0, 100, 0)
        );
        let u = union_masks(&a, &b);
        assert_eq!(u.rect, rect(0, 0, 6, 3));
        assert_eq!(
            (u.alpha_at(1, 1), u.alpha_at(3, 1), u.alpha_at(5, 2)),
            (200, 200, 100)
        );
        assert_eq!(u.alpha_at(5, 0), 0);
        // An empty mask: the other rectangle.
        let empty: GroupMask = Arc::new(AlphaMask::empty());
        assert_eq!(union_masks(&a, &empty).rect, a.rect);
        assert_eq!(intersect_masks(&empty, &b).data.iter().max(), Some(&0));
    }

    #[test]
    fn units() {
        let b = || {
            Some(Rect {
                min_x: 10.0,
                min_y: 20.0,
                max_x: 30.0,
                max_y: 60.0,
            })
        };
        let m = units_matrix(Units::ObjectBoundingBox, Some(&b));
        assert_eq!(m.apply(0.5, 0.5), (20.0, 40.0));
        assert_eq!(
            units_matrix(Units::UserSpaceOnUse, Some(&b)),
            Matrix::IDENTITY
        );
        assert_eq!(
            units_matrix(Units::ObjectBoundingBox, None),
            Matrix::IDENTITY
        );
        let flat = || {
            Some(Rect {
                min_x: 1.0,
                min_y: 2.0,
                max_x: 1.0,
                max_y: 9.0,
            })
        };
        assert_eq!(
            units_matrix(Units::ObjectBoundingBox, Some(&flat)),
            Matrix::IDENTITY
        );
    }
}
