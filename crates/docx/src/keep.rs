//! The markup that the read mode `keep_unknown` keeps, put back by the
//! writer: the children of a properties element merge with the children
//! that the writer gives for the model, and the frame of an image takes the
//! values of the model.

use std::collections::BTreeSet;

use omnidoc_xml::dom::{Token, Tokenizer};
use omnidoc_xml::escape;

use crate::model::*;

static EMPTY: Kept = Kept {
    attrs: String::new(),
    props: Vec::new(),
    props_read: Vec::new(),
    lead: String::new(),
    tail: String::new(),
    sdt: Vec::new(),
    frame: None,
};

/// The kept markup of an element; empty when it has none.
pub(crate) fn kept(k: &Option<Box<Kept>>) -> &Kept {
    k.as_deref().unwrap_or(&EMPTY)
}

/// The kept markup of an element, made when it has none.
pub(crate) fn kept_mut(k: &mut Option<Box<Kept>>) -> &mut Kept {
    k.get_or_insert_with(Box::default)
}

/// Calls `f` with each text of kept XML in `blocks`.
fn raw_in_blocks(blocks: &[Block], f: &mut impl FnMut(&str)) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => raw_in_children(&p.content, f),
            Block::Table(t) => {
                raw_in_kept(&t.kept, f);
                for row in &t.rows {
                    raw_in_kept(&row.kept, f);
                    for cell in &row.cells {
                        raw_in_kept(&cell.kept, f);
                        raw_in_blocks(&cell.blocks, f);
                    }
                }
            }
            Block::Unknown(x) => f(&x.0),
        }
    }
}

fn raw_in_kept(k: &Option<Box<Kept>>, f: &mut impl FnMut(&str)) {
    let k = kept(k);
    f(&k.lead);
    f(&k.tail);
    if let Some(frame) = &k.frame {
        f(&frame.xml);
    }
}

fn raw_in_children(children: &[ParaChild], f: &mut impl FnMut(&str)) {
    for c in children {
        match c {
            ParaChild::Run(r) => raw_in_run(r, f),
            ParaChild::Hyperlink(h) => h.runs.iter().for_each(|r| raw_in_run(r, f)),
            ParaChild::Drawing(d) => raw_in_kept(&d.kept, f),
            ParaChild::Revision(rev) => raw_in_children(&rev.content, f),
            ParaChild::Unknown(x) => f(&x.0),
            ParaChild::CommentStart(_) | ParaChild::CommentEnd(_) => {}
        }
    }
}

fn raw_in_run(r: &Run, f: &mut impl FnMut(&str)) {
    match &r.content {
        RunContent::Unknown(x) => f(&x.0),
        RunContent::AlternateContent(x) => f(&x.0),
        _ => {}
    }
}

/// The largest drawing id (`wp:docPr` `id`) in the XML that a writer
/// copies as it is, 0 when there is none: the writer numbers the drawings
/// that it makes after it, so that no two drawings have one id.
pub(crate) fn max_drawing_id(doc: &Document) -> i64 {
    let mut max = 0;
    let mut f = |xml: &str| {
        if xml.contains("docPr") {
            max = docpr_ids(xml).fold(max, i64::max);
        }
    };
    raw_in_blocks(&doc.body, &mut f);
    for hf in doc.headers.values().chain(doc.footers.values()) {
        raw_in_blocks(&hf.blocks, &mut f);
    }
    for notes in doc.footnotes.iter().chain(&doc.endnotes) {
        notes.by_id.values().for_each(|b| raw_in_blocks(b, &mut f));
    }
    for c in doc.comments.iter().flat_map(|c| c.values()) {
        raw_in_blocks(&c.body, &mut f);
    }
    max
}

/// The schema order of the children of `w:pPr` (ECMA-376 §17.3.1.26).
pub(crate) const PPR_ORDER: &[&str] = &[
    "pStyle",
    "keepNext",
    "keepLines",
    "pageBreakBefore",
    "framePr",
    "widowControl",
    "numPr",
    "suppressLineNumbers",
    "pBdr",
    "shd",
    "tabs",
    "suppressAutoHyphens",
    "kinsoku",
    "wordWrap",
    "overflowPunct",
    "topLinePunct",
    "autoSpaceDE",
    "autoSpaceDN",
    "bidi",
    "adjustRightInd",
    "snapToGrid",
    "spacing",
    "ind",
    "contextualSpacing",
    "mirrorIndents",
    "suppressOverlap",
    "jc",
    "textDirection",
    "textAlignment",
    "textboxTightWrap",
    "outlineLvl",
    "divId",
    "cnfStyle",
    "rPr",
    "sectPr",
    "pPrChange",
];

/// The schema order of the children of `w:rPr` (§17.3.2.28).
pub(crate) const RPR_ORDER: &[&str] = &[
    "rStyle",
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "caps",
    "smallCaps",
    "strike",
    "dstrike",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "noProof",
    "snapToGrid",
    "vanish",
    "webHidden",
    "color",
    "spacing",
    "w",
    "kern",
    "position",
    "sz",
    "szCs",
    "highlight",
    "u",
    "effect",
    "bdr",
    "shd",
    "fitText",
    "vertAlign",
    "rtl",
    "cs",
    "em",
    "lang",
    "eastAsianLayout",
    "specVanish",
    "oMath",
    "rPrChange",
];

/// The schema order of the children of `w:sectPr` (§17.6.17).
pub(crate) const SECT_ORDER: &[&str] = &[
    "headerReference",
    "footerReference",
    "footnotePr",
    "endnotePr",
    "type",
    "pgSz",
    "pgMar",
    "paperSrc",
    "pgBorders",
    "lnNumType",
    "pgNumType",
    "cols",
    "formProt",
    "vAlign",
    "noEndnote",
    "titlePg",
    "textDirection",
    "bidi",
    "rtlGutter",
    "docGrid",
    "printerSettings",
    "sectPrChange",
];

/// The schema order of the children of `w:tblPr` (§17.4.60).
pub(crate) const TBL_ORDER: &[&str] = &[
    "tblStyle",
    "tblpPr",
    "tblOverlap",
    "bidiVisual",
    "tblStyleRowBandSize",
    "tblStyleColBandSize",
    "tblW",
    "jc",
    "tblCellSpacing",
    "tblInd",
    "tblBorders",
    "shd",
    "tblLayout",
    "tblCellMar",
    "tblLook",
    "tblCaption",
    "tblDescription",
    "tblPrChange",
];

/// The order in which Word writes the children of `w:trPr` (the schema
/// takes them in any order).
pub(crate) const TR_ORDER: &[&str] = &[
    "cnfStyle",
    "divId",
    "gridBefore",
    "gridAfter",
    "wBefore",
    "wAfter",
    "cantSplit",
    "trHeight",
    "tblHeader",
    "tblCellSpacing",
    "jc",
    "hidden",
    "ins",
    "del",
    "trPrChange",
];

/// The schema order of the children of `w:tcPr` (§17.4.70).
pub(crate) const TC_ORDER: &[&str] = &[
    "cnfStyle",
    "tcW",
    "gridSpan",
    "hMerge",
    "vMerge",
    "tcBorders",
    "shd",
    "noWrap",
    "tcMar",
    "textDirection",
    "tcFitText",
    "vAlign",
    "hideMark",
    "headers",
    "cellIns",
    "cellDel",
    "cellMerge",
    "tcPrChange",
];

/// The end of the markup construct that starts at `i` (a `<`), after it.
fn construct_end(xml: &str, i: usize) -> usize {
    let rest = &xml[i..];
    let close = |open: &str, end: &str| {
        rest.find(end)
            .map_or(xml.len(), |j| i + j.max(open.len()) + end.len())
    };
    if rest.starts_with("<!--") {
        return close("<!--", "-->");
    }
    if rest.starts_with("<![CDATA[") {
        return close("<![CDATA[", "]]>");
    }
    if rest.starts_with("<?") {
        return close("<?", "?>");
    }
    // A tag: to the `>` that is not in a quoted value.
    let mut quote = None;
    for (j, c) in rest.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), _) if c == q => quote = None,
            (None, '>') => return i + j + 1,
            _ => {}
        }
    }
    xml.len()
}

/// The top-level elements of a fragment, in order; text, comments and
/// processing instructions between them are not given.
pub(crate) fn split_children(xml: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut i, mut depth, mut start) = (0, 0usize, 0);
    while let Some(j) = xml[i..].find('<') {
        let at = i + j;
        let end = construct_end(xml, at);
        let tag = &xml[at..end];
        if tag.starts_with("<!") || tag.starts_with("<?") {
        } else if tag.starts_with("</") {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                out.push(&xml[start..end]);
            }
        } else {
            if depth == 0 {
                start = at;
            }
            if tag.ends_with("/>") {
                if depth == 0 {
                    out.push(tag);
                }
            } else {
                depth += 1;
            }
        }
        i = end;
    }
    out
}

/// The name of an element as written (`w:pgSz`).
pub(crate) fn qname(xml: &str) -> &str {
    let rest = xml.strip_prefix('<').unwrap_or(xml);
    let end = rest
        .find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
        .unwrap_or(rest.len());
    &rest[..end]
}

fn local(qname: &str) -> &str {
    qname.rsplit(':').next().unwrap_or(qname)
}

/// The value of the first attribute of the start tag of `xml` whose local
/// name is `name`, in any namespace.
pub(crate) fn attr_value(xml: &str, name: &str) -> Option<String> {
    let tag = &xml[..construct_end(xml, 0)];
    let mut tokens = Tokenizer::new(tag.as_bytes());
    match tokens.next()? {
        Ok(Token::Start { attrs, .. }) => attrs
            .into_iter()
            .find(|a| a.key == name && a.space != "xmlns")
            .map(|a| a.value),
        _ => None,
    }
}

/// What tells the children of one kind apart: the local name, and the
/// `w:type` of a header or footer reference (there is one of each type).
pub(crate) fn child_key(xml: &str) -> String {
    let name = local(qname(xml));
    if name == "headerReference" || name == "footerReference" {
        let kind = attr_value(xml, "type").unwrap_or_else(|| "default".into());
        return format!("{name} {kind}");
    }
    name.to_string()
}

/// The element and attribute names in `xml` as written, without the
/// namespace declarations.
fn names(xml: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let wrapped = format!("<x>{xml}</x>");
    for token in Tokenizer::new(wrapped.as_bytes()).flatten() {
        if let Token::Start {
            space,
            local,
            attrs,
        } = token
        {
            out.insert(if space.is_empty() {
                local
            } else {
                format!("{space}:{local}")
            });
            for a in attrs {
                if a.space != "xmlns" && !(a.space.is_empty() && a.key == "xmlns") {
                    out.insert(a.full_key());
                }
            }
        }
    }
    out.remove("x");
    out
}

/// The children of one kind in order of the first of each kind, each kind
/// with its children concatenated.
fn grouped<'a>(list: impl IntoIterator<Item = &'a str>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for xml in list {
        let key = child_key(xml);
        match out.iter_mut().find(|(k, _)| *k == key) {
            Some((_, v)) => v.push_str(xml),
            None => out.push((key, xml.to_string())),
        }
    }
    out
}

fn get<'a>(groups: &'a [(String, String)], key: &str) -> &'a str {
    groups
        .iter()
        .find(|(k, _)| k == key)
        .map_or("", |(_, v)| v.as_str())
}

/// The children of a properties element: each child of the `source` (as
/// read) whose kind renders the same for the model as read (`read`) and the
/// model now (`now`) is kept as it is; a kind that changed takes the
/// children of `now`; a kind that `now` adds goes in its place in `order`.
/// The name of each changed element whose source had markup that the
/// model does not read goes into `lost`.
pub(crate) fn merge(
    source: &[String],
    read: &[String],
    now: &str,
    order: &[&str],
    lost: &mut BTreeSet<String>,
) -> String {
    let read = grouped(read.iter().map(String::as_str));
    let now = grouped(split_children(now));
    let src = grouped(source.iter().map(String::as_str));
    let mut out: Vec<(String, String)> = Vec::new();
    let mut done = BTreeSet::new();
    for xml in source {
        let key = child_key(xml);
        let (r, n) = (get(&read, &key), get(&now, &key));
        if r == n {
            out.push((key, xml.clone()));
        } else if done.insert(key.clone()) && !n.is_empty() {
            let mut known = names(r);
            known.extend(names(n));
            known.insert("w:val".into());
            if !names(get(&src, &key)).is_subset(&known) {
                lost.insert(format!(
                    "the markup in {} that the model does not read",
                    qname(xml)
                ));
            }
            out.push((key, n.to_string()));
        }
    }
    let rank = |key: &str| {
        let name = key.split(' ').next().unwrap_or(key);
        order.iter().position(|o| *o == name)
    };
    for (key, n) in &now {
        if get(&src, key).is_empty() && get(&read, key) != n {
            let at = rank(key).and_then(|r| {
                out.iter()
                    .position(|(k, _)| rank(k).is_some_and(|other| other > r))
            });
            out.insert(at.unwrap_or(out.len()), (key.clone(), n.clone()));
        }
    }
    out.into_iter().map(|(_, xml)| xml).collect()
}

/// `xml` with the attribute `name` (matched by its local name, with any
/// prefix) of the first `<tag` element after `after` set to `value`, or
/// added as `name`; `None` when there is no such element.
pub(crate) fn set_attr(
    xml: &str,
    after: &str,
    tag: &str,
    name: &str,
    value: &str,
) -> Option<String> {
    let from = xml.find(after)?;
    let open = format!("<{tag}");
    let at = from
        + xml[from..]
            .match_indices(&open)
            .map(|(i, _)| i)
            .find(|&i| {
                let next = xml[from + i + open.len()..].chars().next();
                next.is_some_and(|c| c.is_ascii_whitespace() || c == '/' || c == '>')
            })?;
    let end = construct_end(xml, at);
    let start_tag = &xml[at..end];
    let value = escape::attr(value);
    // Each attribute as (start, end) of its `name="value"` text.
    let mut i = open.len();
    while !start_tag[i..].trim_start().starts_with(['/', '>']) {
        let eq = start_tag[i..].find('=').map(|j| i + j)?;
        let attr_name = start_tag[i..eq].trim();
        let quote = start_tag[eq + 1..].find(['"', '\'']).map(|j| eq + 1 + j)?;
        let q = &start_tag[quote..quote + 1];
        let close = start_tag[quote + 1..].find(q).map(|j| quote + 1 + j)?;
        if local(attr_name) == local(name) && !attr_name.starts_with("xmlns") {
            return Some(format!(
                "{}{value}{}",
                &xml[..at + quote + 1],
                &xml[at + close..]
            ));
        }
        i = close + 1;
    }
    // The element does not have it: it goes at the end of the tag.
    let insert = if start_tag.ends_with("/>") {
        end - 2
    } else {
        end - 1
    };
    Some(format!(
        "{} {name}=\"{value}\"{}",
        &xml[..insert],
        &xml[insert..]
    ))
}

/// The `id` of each `docPr` element in `xml` (the drawing ids of a part).
pub(crate) fn docpr_ids(xml: &str) -> impl Iterator<Item = i64> + '_ {
    xml.match_indices("docPr").filter_map(move |(i, _)| {
        let before = xml[..i].chars().last()?;
        let after = xml[i + 5..].chars().next()?;
        if !(before == '<' || before == ':') || !after.is_ascii_whitespace() {
            return None;
        }
        let start = xml[..i].rfind('<')?;
        attr_value(&xml[start..], "id")?.parse().ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn children_split_at_the_top_level() {
        let xml = r#"<w:a x=">"/><!-- c --><w:b><w:c/>t</w:b> <w:d></w:d>"#;
        assert_eq!(
            split_children(xml),
            [r#"<w:a x=">"/>"#, "<w:b><w:c/>t</w:b>", "<w:d></w:d>"]
        );
    }

    #[test]
    fn keys_tell_references_apart() {
        assert_eq!(child_key(r#"<w:pgSz w:w="1"/>"#), "pgSz");
        assert_eq!(
            child_key(r#"<w:headerReference w:type="even" r:id="rId1"/>"#),
            "headerReference even"
        );
        assert_eq!(
            child_key(r#"<w:footerReference r:id="rId1"/>"#),
            "footerReference default"
        );
    }

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_merge_keeps_what_did_not_change() {
        let source = strings(&[
            r#"<w:rFonts w:ascii="A" w:eastAsia="E"/>"#,
            "<w:lang w:val=\"fr\"/>",
        ]);
        let read = strings(&[r#"<w:rFonts w:ascii="A"/>"#]);
        let mut lost = BTreeSet::new();
        // Unchanged: the source as it is.
        let same = merge(
            &source,
            &read,
            r#"<w:rFonts w:ascii="A"/>"#,
            RPR_ORDER,
            &mut lost,
        );
        assert_eq!(same, source.concat());
        // A new child goes in its place.
        let bold = merge(
            &source,
            &read,
            r#"<w:rFonts w:ascii="A"/><w:b/>"#,
            RPR_ORDER,
            &mut lost,
        );
        assert_eq!(
            bold,
            r#"<w:rFonts w:ascii="A" w:eastAsia="E"/><w:b/><w:lang w:val="fr"/>"#
        );
        assert!(lost.is_empty());
        // A changed child is the model's, and the lost markup is told.
        let font = merge(
            &source,
            &read,
            r#"<w:rFonts w:ascii="B"/>"#,
            RPR_ORDER,
            &mut lost,
        );
        assert_eq!(font, r#"<w:rFonts w:ascii="B"/><w:lang w:val="fr"/>"#);
        assert_eq!(
            lost.into_iter().collect::<Vec<_>>(),
            ["the markup in w:rFonts that the model does not read"]
        );
        // A removed child goes.
        let mut lost = BTreeSet::new();
        let gone = merge(&source, &read, "", RPR_ORDER, &mut lost);
        assert_eq!(gone, "<w:lang w:val=\"fr\"/>");
        assert!(lost.is_empty());
    }

    #[test]
    fn an_attribute_is_set_or_added() {
        let xml = r#"<a:x/><wp:extent cx="1" cy='2'/><a:blip r:embed="rId1"></a:blip>"#;
        assert_eq!(
            set_attr(xml, "", "wp:extent", "cy", "5").unwrap(),
            r#"<a:x/><wp:extent cx="1" cy='5'/><a:blip r:embed="rId1"></a:blip>"#
        );
        assert_eq!(
            set_attr(xml, "", "a:blip", "embed", "rId9").unwrap(),
            r#"<a:x/><wp:extent cx="1" cy='2'/><a:blip r:embed="rId9"></a:blip>"#
        );
        assert_eq!(
            set_attr(xml, "", "wp:extent", "title", "a<b").unwrap(),
            r#"<a:x/><wp:extent cx="1" cy='2' title="a&lt;b"/><a:blip r:embed="rId1"></a:blip>"#
        );
        assert_eq!(set_attr(xml, "<a:blip", "wp:extent", "cx", "1"), None);
    }

    #[test]
    fn drawing_ids() {
        let xml = r#"<wp:docPr id="4" name="a"/><wp:docPrX id="9"/><docPr id="7"/>"#;
        assert_eq!(docpr_ids(xml).collect::<Vec<_>>(), [4, 7]);
    }
}
