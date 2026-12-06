//! Conditional formatting (the reader). Port of the reading part of Go
//! `cf.go`.

use std::sync::Arc;

use crate::dom::Element;
use crate::parse::on_off;
use crate::Style;

/// One `conditionalFormatting` block: its ranges and its rules.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConditionalFormatting {
    /// The `sqref` ranges (`A1:B4`).
    pub ranges: Vec<String>,
    pub rules: Vec<CfRule>,
}

/// One rule. `raw` is the `cfRule` element as written, so that a rule kind
/// with no typed fields (data bars, colour scales, icon sets) can be
/// written back unchanged.
#[derive(Clone, Debug, Default, PartialEq)]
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
    pub raw: Vec<u8>,
}

/// An `int` attribute read as Go `strconv.Atoi(SelectAttrValue(name, dflt))`
/// with the error ignored.
pub(crate) fn atoi_attr(el: &Element, key: &str, default: &str) -> i64 {
    omnidoc_gostd::atoi_go(el.attr_or(key, default)).0
}

/// A `dxfId` as an index of the differential formats.
pub(crate) fn dxf(el: &Element, dxfs: &[Arc<Style>]) -> Option<Arc<Style>> {
    match omnidoc_gostd::atoi_go(el.attr_or("dxfId", "")) {
        (id, true) => usize::try_from(id).ok().and_then(|i| dxfs.get(i)).cloned(),
        _ => None,
    }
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
