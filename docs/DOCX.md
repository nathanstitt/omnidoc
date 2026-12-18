# DOCX — status and open work

Shipped features are inventoried in [../FEATURES.md](../FEATURES.md); this file holds what is
NOT done.

- **DOCX fonts** — de-obfuscate embedded `word/fonts/*` (improves bold/italic fidelity), and give
  DOCX the system-font default (it currently resolves bundled-only; the `OsFontProvider` seam exists
  in `crates/layout-font`, but `docx_document` in `crates/omnidoc/src/document.rs` does not install it).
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
  relationship and the default section references with it. A removed note, comment or media
  part keeps the references that the body still has (the host must remove them).
- **Editor: the text split around a run-level unknown element** — in the mode `keep_unknown`,
  `<w:t>a</w:t><w:lastRenderedPageBreak/><w:t>b</w:t>` is three runs (`a`, the element, `b`); the
  default read gives one run `ab`. The layout makes two text boxes of `a` and `b`. The pixels of
  the fixtures are equal (test `the_render_skips_unknown_nodes`), but shaping across the
  boundary (a ligature, a kerning pair) is not proven. The render pipeline reads with the
  default mode, so this applies only to a host that renders a model of the editor.
