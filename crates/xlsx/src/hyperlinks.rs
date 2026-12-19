//! Cell hyperlinks (the reader).

use std::collections::HashMap;

use crate::autofilter::strip_anchors;
use crate::dom::{namespace_uri, Element};
use crate::package::{is_rel_namespace, Relationship, NS_RELATIONSHIPS, NS_RELATIONSHIPS_STRICT};

/// A transitional or strict hyperlink relationship.
pub(crate) fn is_hyperlink_rel(rel_type: &str) -> bool {
    rel_type
        .strip_suffix("/hyperlink")
        .is_some_and(|ns| ns == NS_RELATIONSHIPS || ns == NS_RELATIONSHIPS_STRICT)
}

/// One cell (or range) hyperlink.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Hyperlink {
    /// The cell or range (`B7`, `A1:C1`), with no `$`.
    pub r#ref: String,
    /// The external target, from the `r:id` relationship.
    pub url: String,
    /// The target in the workbook (`Sheet2!A1`, a defined name), or "".
    pub location: String,
    pub display: String,
    pub tooltip: String,
}

/// The relationship id of an element: the `id` attribute with a prefix bound to a
/// relationships namespace. `ancestors` ends with the element.
pub(crate) fn rel_id_value(ancestors: &[&Element]) -> String {
    let Some(el) = ancestors.last() else {
        return String::new();
    };
    el.attrs
        .iter()
        .find(|a| {
            a.key == "id"
                && !a.space.is_empty()
                && is_rel_namespace(namespace_uri(ancestors, &a.space))
        })
        .map(|a| a.value.clone())
        .unwrap_or_default()
}

pub(crate) fn parse_hyperlinks(
    root: &Element,
    rels: &HashMap<String, Relationship>,
) -> Vec<Hyperlink> {
    let Some(hl) = root.child("hyperlinks") else {
        return Vec::new();
    };
    hl.children_named("hyperlink")
        .map(|el| {
            let id = rel_id_value(&[root, hl, el]);
            let url = rels
                .get(&id)
                .filter(|r| !id.is_empty() && is_hyperlink_rel(&r.rel_type))
                .map(|r| r.target.clone())
                .unwrap_or_default();
            Hyperlink {
                r#ref: strip_anchors(el.attr_or("ref", "")),
                location: el.attr_or("location", "").into(),
                display: el.attr_or("display", "").into(),
                tooltip: el.attr_or("tooltip", "").into(),
                url,
            }
        })
        .collect()
}
