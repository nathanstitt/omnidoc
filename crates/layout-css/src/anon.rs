//! Anonymous boxes and whitespace (CSS 2.1 §9.2 and §16.6.1). Port of Go
//! `anon.go`.

use omnidoc_css::white_space_flags;

use crate::boxtree::{BoxKind, BoxNode, DisplayKind, FormattingContext};

/// Makes a box tree regular, bottom-up: an inline with a block-level child
/// is split; collapsible whitespace is collapsed and whitespace between
/// blocks is removed; in a block container with a block-level child, each
/// run of inline content gets an anonymous block.
pub(crate) fn normalize(b: &mut BoxNode) {
    for c in &mut b.children {
        normalize(c);
    }
    let children = split_block_in_inline(std::mem::take(&mut b.children));
    let children = handle_whitespace(children, b.kind.is_block_level());
    b.children = children;
    if b.kind.is_block_level()
        && matches!(
            b.formatting,
            FormattingContext::Block | FormattingContext::Inline
        )
    {
        b.children = wrap_inline_runs(std::mem::take(&mut b.children));
        // A container with a block-level child is a block context; with
        // inline content only, an inline context; with no child, a block
        // context.
        let block = b.children.is_empty() || b.children.iter().any(BoxNode::is_block_level_outer);
        b.formatting = if block {
            FormattingContext::Block
        } else {
            FormattingContext::Inline
        };
    }
}

/// Replaces each inline that has a block-level child by its pieces: the
/// block-level children at this level, and an anonymous inline (with the
/// style of the inline) for each run of the other children.
fn split_block_in_inline(children: Vec<BoxNode>) -> Vec<BoxNode> {
    let mut out = Vec::with_capacity(children.len());
    for mut c in children {
        if c.kind != BoxKind::Inline || !c.children.iter().any(BoxNode::is_block_level_outer) {
            out.push(c);
            continue;
        }
        let style = c.style.clone();
        let mut run = Vec::new();
        let flush = |run: &mut Vec<BoxNode>, out: &mut Vec<BoxNode>| {
            if !run.is_empty() {
                out.push(BoxNode {
                    kind: BoxKind::AnonInline,
                    style: style.clone(),
                    display: DisplayKind::Inline,
                    formatting: FormattingContext::Inline,
                    children: std::mem::take(run),
                    ..Default::default()
                });
            }
        };
        for piece in std::mem::take(&mut c.children) {
            if piece.is_block_level_outer() {
                flush(&mut run, &mut out);
                out.push(piece);
            } else {
                run.push(piece);
            }
        }
        flush(&mut run, &mut out);
    }
    out
}

/// With a block-level child, puts each run of inline-level children in an
/// anonymous block.
fn wrap_inline_runs(children: Vec<BoxNode>) -> Vec<BoxNode> {
    if !children.iter().any(BoxNode::is_block_level_outer) {
        return children;
    }
    let mut out = Vec::new();
    let mut run = Vec::new();
    let flush = |run: &mut Vec<BoxNode>, out: &mut Vec<BoxNode>| {
        if !run.is_empty() {
            out.push(BoxNode {
                kind: BoxKind::AnonBlock,
                display: DisplayKind::Block,
                formatting: FormattingContext::Inline,
                children: std::mem::take(run),
                ..Default::default()
            });
        }
    };
    for c in children {
        if c.is_block_level_outer() {
            flush(&mut run, &mut out);
            out.push(c);
        } else {
            run.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// Collapses the whitespace of each text box for its `white-space`, and
/// removes a text box of collapsible whitespace that is next to a block,
/// or first or last, in a block container.
fn handle_whitespace(mut children: Vec<BoxNode>, parent_is_block_container: bool) -> Vec<BoxNode> {
    for c in children.iter_mut().filter(|c| c.kind == BoxKind::Text) {
        let (collapse, keep_newlines, _) = white_space_flags(&c.style.white_space);
        if collapse {
            c.text = collapse_whitespace(&c.text, keep_newlines);
        }
    }
    let block: Vec<bool> = children.iter().map(BoxNode::is_block_level_outer).collect();
    let last = children.len().saturating_sub(1);
    let mut i = 0;
    children.retain(|c| {
        let at = i;
        i += 1;
        if !c.is_whitespace_text() || !parent_is_block_container {
            return true;
        }
        let (collapse, keep_newlines, _) = white_space_flags(&c.style.white_space);
        let disposable = collapse && (!keep_newlines || !c.text.contains('\n'));
        let next_to_block = at == 0 || at == last || block[at - 1] || block[at + 1];
        !(disposable && next_to_block)
    });
    children
}

fn is_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C')
}

pub(crate) fn is_all_whitespace(s: &str) -> bool {
    s.chars().all(is_whitespace)
}

/// Each run of whitespace as one space. With `keep_newlines` (`pre-line`)
/// a newline stays, and ends a run.
fn collapse_whitespace(s: &str, keep_newlines: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_run = false;
    for c in s.chars() {
        if keep_newlines && c == '\n' {
            out.push('\n');
            in_run = false;
        } else if is_whitespace(c) {
            if !in_run {
                out.push(' ');
            }
            in_run = true;
        } else {
            out.push(c);
            in_run = false;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestCollapseWS*.
    #[test]
    fn whitespace() {
        assert_eq!(collapse_whitespace("  a \n\t b  ", false), " a b ");
        assert_eq!(collapse_whitespace("a  \n  b\n\nc", true), "a \n b\n\nc");
        assert!(
            is_all_whitespace(" \n\t") && is_all_whitespace("") && !is_all_whitespace("\u{A0}")
        );
    }
}
