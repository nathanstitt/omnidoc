//! Footnotes in pages: the body of a footnote ([`BoxNode::footnote`]) is at
//! the foot of the page that holds its call, under a separator, as Word and
//! LibreOffice place them. All the notes of a page are there in full but
//! the last one: it can continue at the foot of the next page, after the
//! continuation separator, before the notes of that page.

use crate::boxtree::BoxNode;
use crate::engine::Engine;
use crate::fragment::FragId;
use crate::geom::used_edges;
use crate::paginate::PageBucket;

impl<'a> Engine<'a> {
    /// The calls of footnotes in the subtree of a fragment, in tree order:
    /// the Y of each call and the fragment of its note body, laid out at
    /// the width `width`.
    pub(crate) fn footnote_calls(&mut self, id: FragId, width: f64) -> Vec<(f64, FragId)> {
        let mut calls = Vec::new();
        let mut stack = vec![id];
        while let Some(f) = stack.pop() {
            let fr = self.fr(f);
            let (y, note) = (fr.y, fr.node.and_then(|b| b.footnote.as_deref()));
            stack.extend(fr.children.iter().rev());
            if let Some(note) = note {
                let frag = self.note_fragment(note, width);
                calls.push((y, frag));
            }
        }
        calls
    }

    /// The note bodies of the footnote calls in the subtree of a fragment.
    pub(crate) fn notes_in(&mut self, id: FragId, width: f64) -> Vec<FragId> {
        self.footnote_calls(id, width)
            .into_iter()
            .map(|(_, n)| n)
            .collect()
    }

    /// The fragment of a note body, laid out one time for each width.
    fn note_fragment(&mut self, note: &'a BoxNode, width: f64) -> FragId {
        let key = (note as *const BoxNode, width.to_bits());
        if let Some(&f) = self.note_frags.get(&key) {
            return f;
        }
        let f = self.layout_tree(note, width);
        self.note_frags.insert(key, f);
        f
    }

    /// The height of the separator above the notes of a page: the
    /// continuation separator when the first note continues from the page
    /// before.
    fn separator_height(&mut self, continued: bool, width: f64) -> f64 {
        // The layout of the separator is kept with those of the notes: it
        // is measured for each block of a page with notes.
        let Some(sep) = self.separator_box(continued) else {
            return 0.0;
        };
        let f = self.note_fragment(sep, width);
        self.fr(f).h
    }

    fn separator_box(&self, continued: bool) -> Option<&'a BoxNode> {
        let area = self.footnote_area;
        if continued {
            area.continuation.or(area.separator)
        } else {
            area.separator
        }
    }

    /// A new fragment of the separator, for one page.
    fn separator_fragment(&mut self, continued: bool, width: f64) -> Option<FragId> {
        let sep = self.separator_box(continued)?;
        Some(self.layout_tree(sep, width))
    }

    /// The height that the notes of the page `cur` and the notes `more`
    /// need at the foot of the page: the separator, all the notes but the
    /// last in full, and the first line of the last one, which can continue
    /// on the next page.
    pub(crate) fn notes_need(&mut self, cur: &PageBucket, more: &[FragId], width: f64) -> f64 {
        let notes: Vec<FragId> = cur.notes.iter().chain(more).copied().collect();
        let Some((&last, before)) = notes.split_last() else {
            return 0.0;
        };
        let full: f64 = before.iter().map(|&n| self.fr(n).h).sum();
        self.separator_height(cur.continued, width) + full + self.first_line_height(last)
    }

    /// The height of a note from its top to the bottom of its first line.
    fn first_line_height(&self, note: FragId) -> f64 {
        let top = self.fr(note).y;
        let mut stack = vec![note];
        while let Some(f) = stack.pop() {
            let fr = self.fr(f);
            if let [first, second, ..] = &fr.lines[..] {
                let ed = fr.node.map(|b| used_edges(b, fr.w)).unwrap_or_default();
                let lh = (second.baseline_y - first.baseline_y).max(0.0);
                return (fr.y + ed.bt + ed.pt + lh - top).min(self.fr(note).h);
            }
            if !fr.lines.is_empty() {
                return (fr.y + fr.h - top).min(self.fr(note).h);
            }
            stack.extend(fr.children.iter().rev());
        }
        self.fr(note).h
    }

    /// The lowest bottom of a block that a page break can keep on the page
    /// `cur` with the notes of the calls above it: the page area `room`
    /// less the notes of the page and of the calls of `b` that are above
    /// the bottom.
    pub(crate) fn split_limit(&mut self, cur: &PageBucket, b: FragId, room: f64, w: f64) -> f64 {
        let calls = self.footnote_calls(b, w);
        let mut limit = cur.top + room - self.notes_need(cur, &[], w);
        // Each step adds the notes of the calls above the limit; the limit
        // only goes up the page, so it ends after one step for each call.
        for _ in 0..=calls.len() {
            let above: Vec<FragId> = calls
                .iter()
                .filter(|(y, _)| *y < limit)
                .map(|(_, n)| *n)
                .collect();
            let next = cur.top + room - self.notes_need(cur, &above, w);
            if next >= limit - 0.01 {
                break;
            }
            limit = next;
        }
        limit
    }

    /// Ends the page `cur`: its notes that do not fit under its blocks go,
    /// with the part of a note that a break splits, to `next`, which then
    /// becomes `cur`.
    pub(crate) fn close_page(
        &mut self,
        buckets: &mut Vec<PageBucket>,
        cur: &mut PageBucket,
        mut next: PageBucket,
        page_h: f64,
    ) {
        let carry = self.settle_notes(cur, page_h);
        next.continued = !carry.is_empty();
        next.notes.splice(0..0, carry);
        buckets.push(std::mem::replace(cur, next));
    }

    /// Keeps the notes of a page that fit under its blocks; gives the rest.
    fn settle_notes(&mut self, page: &mut PageBucket, page_h: f64) -> Vec<FragId> {
        if page.notes.is_empty() {
            return Vec::new();
        }
        let width = page.notes.first().map_or(0.0, |&n| self.fr(n).w);
        let used = page
            .blocks
            .iter()
            .map(|&b| self.fr(b).y + self.fr(b).h - page.top)
            .fold(0.0, f64::max);
        let mut room = page_h - used - self.separator_height(page.continued, width);
        let (mut kept, mut carry) = (Vec::new(), Vec::new());
        for n in std::mem::take(&mut page.notes) {
            let h = self.fr(n).h;
            if !carry.is_empty() {
                carry.push(n);
            } else if h <= room + 0.5 {
                kept.push(n);
                room -= h;
            } else {
                let res = if self.line_splittable(n) {
                    let bottom = self.fr(n).y + room;
                    self.split_any_block_for_page(n, bottom, 1, 1).parts()
                } else {
                    None
                };
                match res {
                    Some((head, tail)) => {
                        kept.push(head);
                        carry.push(tail);
                    }
                    None => carry.push(n),
                }
            }
        }
        // A page of notes only keeps one note at least, so that the notes
        // end.
        if kept.is_empty() && page.blocks.is_empty() && !carry.is_empty() {
            self.log("css pagination: a footnote is taller than the page; overflowing");
            kept.push(carry.remove(0));
        }
        page.notes = kept;
        carry
    }

    /// The fragments of the separator and of the notes of a page, at the
    /// foot of its page area of height `content_h`, from the X `x`.
    pub(crate) fn place_notes(&mut self, page: &PageBucket, content_h: f64, x: f64) -> Vec<FragId> {
        let Some(&first) = page.notes.first() else {
            return Vec::new();
        };
        let width = self.fr(first).w;
        let mut out: Vec<FragId> = self
            .separator_fragment(page.continued, width)
            .into_iter()
            .collect();
        out.extend(&page.notes);
        let total: f64 = out.iter().map(|&f| self.fr(f).h).sum();
        let mut y = content_h - total;
        for &f in &out {
            let (fx, fy, fh) = (self.fr(f).x, self.fr(f).y, self.fr(f).h);
            self.frags.translate(f, x - fx, y - fy);
            y += fh;
        }
        out
    }
}
