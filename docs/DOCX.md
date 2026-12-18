# DOCX — status and open work

Shipped features are inventoried in [../FEATURES.md](../FEATURES.md); this file holds what is
NOT done.

- **DOCX fonts** — de-obfuscate embedded `word/fonts/*` (improves bold/italic fidelity), and give
  DOCX the system-font default (it currently resolves bundled-only; the `OsFontProvider` seam exists
  in `crates/layout-font`, but `docx_document` in `crates/omnidoc/src/document.rs` does not install it).
- **Render: notes that the page model does not place as Word does** (`crates/omnidoc/src/docx_notes.rs`)
  — the restart `eachPage` needs the page of a reference before the line layout: the numbers
  continue (one log line). Footnotes `beneathText` are at the page bottom (one log line). A note
  number format other than decimal, Roman, letters, `decimalZero`, `chicago` and `none` is
  decimal (one log line); letters past `z` follow CSS (`aa`, `ab`), not Word (`aa`, `bb`). The
  model does not read `customMarkFollows`: such a reference shows its number before the custom
  mark. The model does not keep the mark in the note (`w:footnoteRef`): the render puts the
  number at the start of the first paragraph of the note in the style of that paragraph, not in
  the run style of the mark. A note reference in a header, a footer or a text box shows no note.
  Word keeps a reference line and the first line of its note on one page with widow control;
  the render splits the last note of a page after any line.
- **Render: comments** — Word's print view puts comments in balloons in a margin area that it
  adds to the page; the page model of the CSS engine has only the page area and the margin boxes,
  so the comments are a numbered list after the endnotes (ruling of the notes PR). Replies
  (`commentsExtended`) are listed as comments of their own, not under their parent. A comment
  with a range and no `w:commentReference` is not listed (one log line). The commented range is
  not shaded.
- **Editor: markup that a changed part still loses** — the mode `keep_unknown` keeps the
  unread properties, attributes, content controls, image frames and part roots (`Kept`), but
  not: the children of a hyperlink other than runs and comment marks, the unread attributes of
  `w:br`, a note reference, `w:footnote`/`w:endnote` and `w:comment`, a child of `w:tblGrid`
  other than `w:gridCol` (`w:tblGridChange`), and an inline content control that holds only
  comment marks. A changed part loses these, and the save logs a WARN line for each. A changed
  property child is written from the model and loses its unread attributes (the WARN line names
  it); an image whose anchor, wrap or alignment changed gets the writer's frame (WARN). Fix: a
  `Kept` on `Hyperlink` children and on the run contents.
- **Editor: kept markup at the edges of a content control** — a content control is kept on each
  paragraph, table, run, link, image and revision in it. An element with no `Kept` of its own
  (kept XML, a comment mark) at the first or last place in the control is written outside it.
  A control around table rows or cells is kept as XML: its rows cannot change. A control whose
  content is only kept XML is kept as one XML node.
- **Editor: kept XML between parts** — kept XML does not declare the prefixes that its part root
  declares. Each root that the writer writes declares the prefixes of all kept roots, so a
  paragraph can move between parts; a prefix that two roots bind to two namespaces takes the
  first, and the moved XML can then name the wrong namespace.
- **Editor: the property order of an element that the writer orders** — a merged property
  element keeps the source order and puts a new child in its schema position (`w:trPr` takes
  the order of Word). A source in another order stays in that order.
- **Editor: other references to a removed part** — a removed header or footer takes its
  relationship and the default section references with it; removed notes or comments take
  their relationship (and the comment parts `commentsExtended`, `commentsIds`,
  `commentsExtensible`). The body keeps its note references and comment marks (the host must
  remove them). A media part stays when the last drawing that names it goes, also when the
  removed part was a header with an image: the media part and the relationships of the other
  parts to it are kept.
- **Editor: ids that a copy repeats** — a host that clones a paragraph or a content control
  clones its `Kept`: the copy has the `w14:paraId` and the `w:sdtPr`/`w:id` of the source, and
  Word can repair or drop one of the two. A cloned `RawXml` or `AlternateContent` node keeps
  the `wp:docPr` id of the drawing in it (only kept image frames get a new id). The id that
  tells two equal content controls apart (`SdtWrap`) counts in one part, so after a move of a
  block between parts, two adjacent controls with the same markup and id are written as one
  control.
- **Editor: the errors of the ZIP copy** — a stored entry that the save cannot read raw is
  `Error::NotZip`, and a failure of the ZIP writer (an entry over 4 GB) is `Error::TooLarge`;
  neither names the part. A variant that names the part needs an `Error` change.
- **Editor: the text split around a run-level unknown element** — in the mode `keep_unknown`,
  `<w:t>a</w:t><w:lastRenderedPageBreak/><w:t>b</w:t>` is three runs (`a`, the element, `b`); the
  default read gives one run `ab`. The layout makes two text boxes of `a` and `b`. The pixels of
  the fixtures are equal (test `the_render_skips_unknown_nodes`), but shaping across the
  boundary (a ligature, a kerning pair) is not proven. The render pipeline reads with the
  default mode, so this applies only to a host that renders a model of the editor.
