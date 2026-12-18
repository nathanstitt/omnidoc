//! The auto filter of a sheet (the reader).

use std::sync::Arc;

use crate::cf::{atoi_attr, dxf};
use crate::dom::Element;
use crate::parse::{on_off, on_off_default};
use crate::Style;

/// A sheet's `autoFilter`: the range and the criteria of its columns.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct AutoFilter {
    /// The range in A1 form, with no `$`.
    pub r#ref: String,
    pub columns: Vec<FilterColumn>,
    /// The children that have no typed fields (`sortState`, `extLst`), as
    /// written.
    #[cfg_attr(feature = "serde", serde(with = "crate::serde_bytes_b64::list"))]
    pub extra: Vec<Vec<u8>>,
}

/// One `filterColumn`. At most one kind of filter is set. `raw` is the
/// element as written.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct FilterColumn {
    /// The zero-based offset from the first column of the range.
    pub col_id: i64,
    pub hidden_button: bool,
    /// The values of `filters`: a row shows when the display text of its
    /// cell is one of them.
    pub values: Vec<String>,
    /// Blank cells show too.
    pub blank: bool,
    pub date_groups: Vec<DateGroupItem>,
    pub custom: Option<CustomFilters>,
    pub top10: Option<Top10Filter>,
    pub dynamic: Option<DynamicFilter>,
    pub color: Option<ColorFilter>,
    pub icon: Option<IconFilter>,
    #[cfg_attr(feature = "serde", serde(with = "crate::serde_bytes_b64"))]
    pub raw: Vec<u8>,
}

/// A `dateGroupItem`: a date prefix that matches each cell in the period.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct DateGroupItem {
    pub year: i64,
    pub month: i64,
    pub day: i64,
    pub hour: i64,
    pub minute: i64,
    pub second: i64,
    /// `year`, `month`, `day`, `hour`, `minute` or `second`.
    pub grouping: String,
}

/// `customFilters`: one or two comparisons, joined by AND when `and` is
/// set, else by OR.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct CustomFilters {
    pub and: bool,
    pub filters: Vec<CustomFilter>,
}

/// One comparison. The operator is `equal` when the file gives none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct CustomFilter {
    pub operator: String,
    pub val: String,
}

/// `top10`: the top (or bottom) `val` items, or `val` percent.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Top10Filter {
    pub bottom: bool,
    pub percent: bool,
    #[cfg_attr(feature = "serde", serde(with = "crate::serde_f64"))]
    pub val: f64,
    #[cfg_attr(feature = "serde", serde(default, with = "crate::serde_f64::opt"))]
    pub filter_val: Option<f64>,
}

/// `dynamicFilter` (`aboveAverage`, `today`, `Q1`, …).
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct DynamicFilter {
    pub filter_type: String,
    #[cfg_attr(feature = "serde", serde(default, with = "crate::serde_f64::opt"))]
    pub val: Option<f64>,
    #[cfg_attr(feature = "serde", serde(default, with = "crate::serde_f64::opt"))]
    pub max_val: Option<f64>,
}

/// `colorFilter`: cells whose fill (or font) colour is the colour of
/// `style`.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct ColorFilter {
    pub font_color: bool,
    pub style: Option<Arc<Style>>,
}

/// `iconFilter`: cells that show the icon of the set; `None` matches cells
/// with no icon.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct IconFilter {
    pub icon_set: String,
    pub icon_id: Option<i64>,
}

/// An A1 reference with no `$`.
pub(crate) fn strip_anchors(r: &str) -> String {
    r.replace('$', "")
}

/// A float attribute: 0 for text that is not a number, ±Inf for an
/// overflow.
fn attr_float(el: &Element, key: &str) -> f64 {
    omnidoc_xml::number::parse_float_or_inf(el.attr_or(key, "")).unwrap_or(0.0)
}

/// An optional float: `None` when absent or not valid.
fn attr_float_opt(el: &Element, key: &str) -> Option<f64> {
    let v = el.attr_or(key, "");
    if v.is_empty() {
        return None;
    }
    omnidoc_xml::number::parse_float(v)
}

/// An integer attribute, 0 when it is absent (see
/// [`int_or_limit`](crate::parse::int_or_limit) for other text).
fn attr_int(el: &Element, key: &str) -> i64 {
    atoi_attr(el, key, "")
}

pub(crate) fn parse_auto_filter(root: &Element, dxfs: &[Arc<Style>]) -> Option<AutoFilter> {
    let af_el = root.child("autoFilter")?;
    let mut af = AutoFilter {
        r#ref: strip_anchors(af_el.attr_or("ref", "")),
        ..Default::default()
    };
    for ch in af_el.elements() {
        if ch.tag == "filterColumn" {
            af.columns.push(parse_filter_column(ch, dxfs));
        } else {
            af.extra.push(ch.to_bytes());
        }
    }
    Some(af)
}

pub(crate) fn parse_filter_column(el: &Element, dxfs: &[Arc<Style>]) -> FilterColumn {
    let mut fc = FilterColumn {
        raw: el.to_bytes(),
        col_id: atoi_attr(el, "colId", "0"),
        hidden_button: on_off(el.attr_or("hiddenButton", ""))
            || !on_off_default(el.attr_or("showButton", ""), true),
        ..Default::default()
    };
    if let Some(f) = el.child("filters") {
        fc.blank = on_off(f.attr_or("blank", ""));
        for ch in f.elements() {
            match ch.tag.as_str() {
                "filter" => fc.values.push(ch.attr_or("val", "").into()),
                "dateGroupItem" => fc.date_groups.push(DateGroupItem {
                    year: attr_int(ch, "year"),
                    month: attr_int(ch, "month"),
                    day: attr_int(ch, "day"),
                    hour: attr_int(ch, "hour"),
                    minute: attr_int(ch, "minute"),
                    second: attr_int(ch, "second"),
                    grouping: ch.attr_or("dateTimeGrouping", "").into(),
                }),
                _ => {}
            }
        }
    }
    if let Some(c) = el.child("customFilters") {
        fc.custom = Some(CustomFilters {
            and: on_off(c.attr_or("and", "")),
            filters: c
                .children_named("customFilter")
                .map(|ch| CustomFilter {
                    operator: ch.attr_or("operator", "equal").into(),
                    val: ch.attr_or("val", "").into(),
                })
                .collect(),
        });
    }
    if let Some(t) = el.child("top10") {
        fc.top10 = Some(Top10Filter {
            bottom: !on_off_default(t.attr_or("top", ""), true),
            percent: on_off(t.attr_or("percent", "")),
            val: attr_float(t, "val"),
            filter_val: attr_float_opt(t, "filterVal"),
        });
    }
    if let Some(d) = el.child("dynamicFilter") {
        fc.dynamic = Some(DynamicFilter {
            filter_type: d.attr_or("type", "").into(),
            val: attr_float_opt(d, "val"),
            max_val: attr_float_opt(d, "maxVal"),
        });
    }
    if let Some(c) = el.child("colorFilter") {
        fc.color = Some(ColorFilter {
            font_color: !on_off_default(c.attr_or("cellColor", ""), true),
            style: dxf(c, dxfs),
        });
    }
    if let Some(ic) = el.child("iconFilter") {
        let icon_id = match ic.attr_or("iconId", "") {
            "" => None,
            v => v.parse().ok(),
        };
        fc.icon = Some(IconFilter {
            icon_set: ic.attr_or("iconSet", "").into(),
            icon_id,
        });
    }
    fc
}
