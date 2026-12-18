//! Classic cell notes (the reader).

use crate::dom::Element;
use crate::unmarshal::{attr_int, attr_str, chardata, kids, kids2, one, ShapeError};

pub(crate) const REL_COMMENTS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments";

/// One cell note. `row` and `col` are one-based.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Comment {
    pub row: i64,
    pub col: i64,
    pub author: String,
    pub text: String,
}

/// The notes of a comments part. A part that does not unmarshal, or that
/// repeats an element that CT_Comments, CT_Comment, CT_Rst or CT_RElt
/// allows once, gives none.
pub(crate) fn parse_comments_part(data: Option<&[u8]>) -> Vec<Comment> {
    let Some(part) = data.and_then(|d| crate::dom::Part::parse(d).ok()) else {
        return Vec::new();
    };
    let Some(root) = part.root() else {
        return Vec::new();
    };
    notes(root).unwrap_or_default()
}

fn notes(root: &Element) -> Result<Vec<Comment>, ShapeError> {
    let authors: Vec<String> = kids2(root, "authors", "author")?.map(chardata).collect();
    let mut list = Vec::new();
    for c in kids2(root, "commentList", "comment")? {
        let author_id = attr_int(c, "authorId")?;
        let mut text = String::new();
        if let Some(t) = one(c, "text")? {
            if let Some(x) = one(t, "t")? {
                text.push_str(&chardata(x));
            }
            for r in kids(t, "r") {
                text.push_str(&one(r, "t")?.map(chardata).unwrap_or_default());
            }
        }
        list.push((attr_str(c, "ref"), author_id.unwrap_or(0), text));
    }
    Ok(list
        .into_iter()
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
        .collect())
}
