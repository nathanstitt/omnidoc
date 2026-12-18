# DOCX — status and open work

Shipped features are inventoried in [../FEATURES.md](../FEATURES.md); this file holds what is
NOT done.

- **DOCX fonts** — de-obfuscate embedded `word/fonts/*` (improves bold/italic fidelity), and give
  DOCX the system-font default (it currently resolves bundled-only; the `OsFontProvider` seam exists
  in `crates/layout-font`, but `docx_document` in `crates/omnidoc/src/document.rs` does not install it).
- **Editor: markup in a changed part** — `Editor::save` writes a changed part from the model.
  The model does not hold: the properties that the reader does not read (in `w:pPr`, `w:rPr`,
  `w:tblPr`, `w:trPr`, `w:tcPr`, `w:sectPr`, for example `w:lang`, `w:szCs`, first-page and even
  header references), the `w:sdtPr` of a content control (the control is read as its content),
  the children of a hyperlink other than runs, the attributes of an element (for example
  `w14:paraId`), the namespace declarations and `mc:Ignorable` of the part root, and the frame
  of an image drawing (crop, effects; the writer writes its own frame). A changed part loses
  these (the save logs a WARN line for the part). An unknown element of a namespace that the
  consumer does not know is kept, but the root no longer lists its prefix in `mc:Ignorable`:
  Word reads the elements that it wrote itself, but the extension of another producer can make
  Word refuse the file. Fix: keep each unread property, attribute and the root start tag as raw
  XML in the model, as `RawXml` does for elements.
- **Editor: other references to a removed part** — a removed header or footer takes its
  relationship and the default section references with it. A removed note, comment or media
  part keeps the references that the body still has (the host must remove them).
- **Editor: the text split around a run-level unknown element** — in the mode `keep_unknown`,
  `<w:t>a</w:t><w:lastRenderedPageBreak/><w:t>b</w:t>` is three runs (`a`, the element, `b`); the
  default read gives one run `ab`. The layout makes two text boxes of `a` and `b`. The pixels of
  the fixtures are equal (test `the_render_skips_unknown_nodes`), but shaping across the
  boundary (a ligature, a kerning pair) is not proven. The render pipeline reads with the
  default mode, so this applies only to a host that renders a model of the editor.
