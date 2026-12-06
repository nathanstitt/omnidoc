//! The Markdown frontend: CommonMark and GFM (tables, strikethrough, task
//! lists, autolinks) to an HTML document with the default stylesheet. Port
//! of Go `pkg/internal/markdown`. Go uses goldmark; this port uses `comrak`,
//! so the HTML is the `comrak` HTML (see `docs/port/PORTING.md` for the measured
//! differences).

/// The most block-level containers one line may open (Go
/// `maxBlockNesting`). Go refuses more because goldmark is quadratic in it;
/// the bound is kept so that the same inputs are refused.
const MAX_BLOCK_NESTING: usize = 1024;

use std::fmt::Write;

use comrak::nodes::{NodeValue, TableAlignment};

/// Go `DefaultCSS`.
const DEFAULT_CSS: &str = "body {
\tfont-family: sans-serif;
\tline-height: 1.5;
\tmargin: 32px;
}
h1, h2 {
\tborder-bottom: 1px solid #d8dee4;
\tpadding-bottom: 8px;
}
pre {
\tbackground-color: #f6f8fa;
\tpadding: 16px;
}
code {
\tbackground-color: #f6f8fa;
}
blockquote {
\tmargin-left: 0;
\tpadding-left: 16px;
\tborder-left: 4px solid #d0d7de;
\tcolor: #59636e;
}
table {
\tborder-collapse: collapse;
}
th, td {
\tborder: 1px solid #d0d7de;
\tpadding: 6px 13px;
}
hr {
\tborder: none;
\tborder-top: 4px solid #d8dee4;
}
img {
\tmax-width: 100%;
}
";

/// A line of Markdown opens more block containers than the limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "line {line} opens {depth} block markers, more than the limit of {}",
    MAX_BLOCK_NESTING
)]
pub struct TooDeep {
    pub line: usize,
    pub depth: usize,
}

/// The HTML document, or the refusal of a line that opens more than 1024
/// containers.
pub fn to_html(src: &[u8]) -> Result<Vec<u8>, TooDeep> {
    if let Some((line, depth)) = too_deep(src) {
        return Err(TooDeep { line, depth });
    }
    let mut options = comrak::Options::default();
    options.extension.table = true;
    options.extension.strikethrough = true;
    options.extension.tasklist = true;
    options.extension.autolink = true;
    options.render.r#unsafe = true;
    let text = String::from_utf8_lossy(src);
    let arena = comrak::Arena::new();
    let root = comrak::parse_document(&arena, &text, &options);
    let mut body = String::with_capacity(text.len() * 2);
    // Writing to a `String` cannot fail.
    let _ = GoldmarkCells::format_document(root, &options, &mut body);
    let mut out = Vec::with_capacity(body.len() + 1024);
    out.extend_from_slice(b"<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<style>\n");
    out.extend_from_slice(DEFAULT_CSS.as_bytes());
    out.extend_from_slice(b"</style>\n</head>\n<body>\n");
    out.extend_from_slice(body.as_bytes());
    out.extend_from_slice(b"</body>\n</html>\n");
    Ok(out)
}

// The alignment of a table cell as goldmark writes it (`style`), not as
// comrak writes it (`align`): the CSS engine reads the style.
comrak::create_formatter!(GoldmarkCells, {
    NodeValue::TableCell => |context, node, entering| {
        let header = node
            .parent()
            .is_some_and(|row| matches!(row.data().value, NodeValue::TableRow(ref r) if r.header));
        if entering {
            let column = node.preceding_siblings().count() - 1;
            let align = node
                .parent()
                .and_then(|row| row.parent())
                .and_then(|table| match &table.data().value {
                    NodeValue::Table(t) => t.alignments.get(column).copied(),
                    _ => None,
                });
            context.cr()?;
            context.write_str(if header { "<th" } else { "<td" })?;
            match align {
                Some(TableAlignment::Left) => context.write_str(" style=\"text-align:left\"")?,
                Some(TableAlignment::Right) => context.write_str(" style=\"text-align:right\"")?,
                Some(TableAlignment::Center) => context.write_str(" style=\"text-align:center\"")?,
                _ => {}
            }
            context.write_str(">")?;
        } else {
            context.write_str(if header { "</th>" } else { "</td>" })?;
        }
    },
});

/// Go `deepestBlockNesting`: the first line (1-based) that opens more than
/// the limit, with its count. Lines in a fenced code block are skipped.
fn too_deep(src: &[u8]) -> Option<(usize, usize)> {
    let mut fence: &[u8] = &[];
    let mut worst = 0;
    for (i, line) in src.split(|&b| b == b'\n').enumerate() {
        if !fence.is_empty() {
            if let Some(f) = fence_delimiter(line) {
                if f.starts_with(fence) {
                    fence = &[];
                }
            }
            continue;
        }
        if let Some(f) = fence_delimiter(line) {
            fence = f;
            continue;
        }
        let n = leading_block_markers(line);
        if n > worst {
            worst = n;
            if worst > MAX_BLOCK_NESTING {
                return Some((i + 1, worst));
            }
        }
    }
    None
}

/// Go `leadingBlockMarkers`: the container markers at the start of a line.
fn leading_block_markers(line: &[u8]) -> usize {
    let (mut n, mut i) = (0, 0);
    let blank = |b: u8| b == b' ' || b == b'\t';
    while i < line.len() {
        while i < line.len() && blank(line[i]) {
            i += 1;
        }
        let Some(&c) = line.get(i) else {
            break;
        };
        match c {
            b'>' => {
                n += 1;
                i += 1;
            }
            b'-' | b'*' | b'+' => {
                if !line.get(i + 1).is_some_and(|&b| blank(b)) {
                    return n;
                }
                n += 1;
                i += 1;
            }
            b'0'..=b'9' => {
                let mut j = i;
                while line.get(j).is_some_and(u8::is_ascii_digit) {
                    j += 1;
                }
                if !matches!(line.get(j), Some(b'.' | b')')) {
                    return n;
                }
                j += 1;
                if !line.get(j).is_some_and(|&b| blank(b)) {
                    return n;
                }
                n += 1;
                i = j;
            }
            _ => return n,
        }
    }
    n
}

/// Go `fenceDelimiter`: the run of three or more backticks or tildes that
/// opens or closes a fence, after up to three spaces.
fn fence_delimiter(line: &[u8]) -> Option<&[u8]> {
    let mut i = 0;
    while i < line.len() && i < 3 && line[i] == b' ' {
        i += 1;
    }
    let c = *line.get(i)?;
    if c != b'`' && c != b'~' {
        return None;
    }
    let mut j = i;
    while line.get(j) == Some(&c) {
        j += 1;
    }
    (j - i >= 3).then(|| &line[i..j])
}
