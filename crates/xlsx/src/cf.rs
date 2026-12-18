//! Conditional formatting (the reader).

use std::sync::Arc;

use crate::dom::Element;
use crate::parse::on_off;
use crate::Style;

/// One `conditionalFormatting` block: its ranges and its rules.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct ConditionalFormatting {
    /// The `sqref` ranges (`A1:B4`).
    pub ranges: Vec<String>,
    pub rules: Vec<CfRule>,
}

/// One rule. `raw` is the `cfRule` element as written, so that a rule kind
/// with no typed fields (data bars, colour scales, icon sets) can be
/// written back unchanged.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct CfRule {
    /// The rule type (`cellIs`, `containsText`, `expression`, …).
    pub rule_type: String,
    pub operator: String,
    pub formulas: Vec<String>,
    pub text: String,
    /// 1 is the highest priority.
    pub priority: i64,
    pub stop_if_true: bool,
    /// The differential format of the rule.
    pub style: Option<Arc<Style>>,
    #[cfg_attr(feature = "serde", serde(with = "crate::serde_bytes_b64"))]
    pub raw: Vec<u8>,
}

/// An integer attribute, or `default` when it is absent (see
/// [`int_or_limit`](crate::parse::int_or_limit) for other text).
pub(crate) fn atoi_attr(el: &Element, key: &str, default: &str) -> i64 {
    crate::parse::int_or_limit(el.attr_or(key, default))
}

/// A `dxfId` as an index of the differential formats.
pub(crate) fn dxf(el: &Element, dxfs: &[Arc<Style>]) -> Option<Arc<Style>> {
    let id: i64 = el.attr_or("dxfId", "").parse().ok()?;
    usize::try_from(id).ok().and_then(|i| dxfs.get(i)).cloned()
}

pub(crate) fn parse_cf(root: &Element, dxfs: &[Arc<Style>]) -> Vec<ConditionalFormatting> {
    root.children_named("conditionalFormatting")
        .map(|cf_el| ConditionalFormatting {
            ranges: cf_el
                .attr_or("sqref", "")
                .split_whitespace()
                .map(str::to_string)
                .collect(),
            rules: cf_el
                .children_named("cfRule")
                .map(|rule| CfRule {
                    rule_type: rule.attr_or("type", "").into(),
                    operator: rule.attr_or("operator", "").into(),
                    text: rule.attr_or("text", "").into(),
                    priority: atoi_attr(rule, "priority", "0"),
                    stop_if_true: on_off(rule.attr_or("stopIfTrue", "")),
                    formulas: rule.children_named("formula").map(Element::text).collect(),
                    style: rule
                        .attr("dxfId")
                        .filter(|v| !v.is_empty())
                        .and_then(|_| dxf(rule, dxfs)),
                    raw: rule.to_bytes(),
                })
                .collect(),
        })
        .collect()
}
