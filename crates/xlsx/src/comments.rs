//! Classic cell notes (the reader). Port of the reading part of Go
//! `comments.go`.

use crate::unmarshal::{attr_int, attr_str, chardata, kids, kids2};

pub(crate) const REL_COMMENTS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments";

/// One cell note. `row` and `col` are one-based.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comment {
    pub row: i64,
    pub col: i64,
    pub author: String,
    pub text: String,
}

/// The notes of a comments part. A part that does not unmarshal gives
/// none.
pub(crate) fn parse_comments_part(data: Option<&[u8]>) -> Vec<Comment> {
    let Some(part) = data.and_then(|d| crate::dom::Part::parse(d).ok()) else {
        return Vec::new();
    };
    let Some(root) = part.root() else {
        return Vec::new();
    };
    let authors: Vec<String> = kids2(root, "authors", "author").map(chardata).collect();
    let mut list = Vec::new();
    for c in kids2(root, "commentList", "comment") {
        let Ok(author_id) = attr_int(c, "authorId") else {
            return Vec::new();
        };
        let mut text = String::new();
        for t in kids(c, "text") {
            for x in kids(t, "t") {
                text.push_str(&chardata(x));
            }
        }
        for t in kids(c, "text") {
            for r in kids(t, "r") {
                text.push_str(&kids(r, "t").last().map(chardata).unwrap_or_default());
            }
        }
        list.push((attr_str(c, "ref"), author_id.unwrap_or(0), text));
    }
    list.into_iter()
        .filter_map(|(r, author_id, text)| {
            let (row, col) = crate::coords::parse_cell_ref(&r).ok()?;
            let author = usize::try_from(author_id)
                .ok()
                .and_then(|i| authors.get(i))
                .cloned()
                .unwrap_or_default();
            Some(Comment {
                row,
                col,
                author,
                text,
            })
        })
        .collect()
}
