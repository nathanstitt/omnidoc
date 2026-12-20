# Backlog — outstanding fidelity work

The single list of what is NOT done. Shipped work lives in [../FEATURES.md](../FEATURES.md);
deliberate exclusions live in [SCOPE.md](SCOPE.md). Prose on subsystems in progress is in
[CSS-LAYOUT.md](CSS-LAYOUT.md), [PDF.md](PDF.md), [DOCX.md](DOCX.md), and [SVG.md](SVG.md).

**Goal:** fix every fidelity issue in the engine — HTML/CSS, PDF, and DOCX-render — until the
only remaining gaps are the explicitly out-of-scope ones. Each fix lands with a fixture/test in
the same PR, mutation-verified.

Status legend: ☐ open · ◐ in progress.

## Where it stands

**53 open · 2 in progress**, audited against the code on 2026-09-01 (see below). On 2026-12-05,
after the port to Rust, the code names were changed to the Rust names, and the two items that
applied only to the Go rasterizer (per-glyph paint allocations, `over()` alpha) were removed. The
Go defects that the port kept are listed in [port/PORTING.md](port/PORTING.md), section
"Follow-ups (after parity)". The engine is
feature-complete across its stated scope; what remains is a long tail of approximations, each
degrading gracefully — and, where a degradation changes rendering, saying so in the log.

This file replaced three overlapping documents (`FIDELITY-BACKLOG.md`, `GAPS-REMEDIATION.md`,
`GAPS-REMEDIATION-2.md`) that had accumulated ~1,100 lines of prose about finished work, against
CLAUDE.md's rule that these files hold only what is outstanding. The write-ups for completed work
are in git history — `git log --diff-filter=D --name-only` finds the removing commit, and
`git show <rev>^:docs/GAPS-REMEDIATION.md` reads any of them at full length. The design rationale
for each shipped item is also in its own PR and commit messages.

**Every entry below was checked against the code when this file was written**, because the
document it replaced warned that its own checkboxes were untrustworthy and named five stale
entries. That warning was justified and was still under-counting: this audit found three more.
Two were entries claiming work was outstanding when it had shipped (`transform`, `writing-mode`);
one, E1, ran the other way and claimed more had shipped than actually had. **Re-verify before
trusting any entry that has aged** — grep for the claimed symptom first.

---

## HTML/CSS — positioning

- ☐ **C1. Precise static-position solve** for an all-`auto`-offset abs box (today approximates to the
  containing block's top-left). *Deferred (Medium).* Needs each abs box's hypothetical in-flow position
  captured at collection time (`layout_block_children`) and threaded onto the pending positioned
  boxes (`PendingPos`) — it touches the core positioning path. The approximation is documented and
  logged (`crates/layout-css/src/engine.rs`, "static-position approximation"). Low frequency: all-auto abs is uncommon.
- ☐ **C4. Percentage `top`/`bottom` against an auto-height containing block.** *Deferred (Medium).*
  Vertical percentages resolve against the CB's computed height; an auto-height CB's height does not
  account for the out-of-flow box. Documented edge case, low value.
- ☐ **C5. `bottom`-only auto-height abs box.** *Deferred (Medium).* Needs a shrink-to-fit HEIGHT (the C2
  machinery, but vertical); the engine measures content WIDTH only — the same single-axis limitation D3,
  flex, grid, and table vertical-content sizing all share. Documented and logged (`engine.rs`,
  "positioned against a provisional height").
- ☐ **C6. `position: relative` on a text-only inline box.** *Deferred (Medium–large).* Structural: a
  `BoxKind::Inline` box generates no fragment (its glyphs flatten into the parent's lines), so there is
  nothing to carry `rel_offset_x`/`rel_offset_y`. Needs inline-box fragments or a per-run offset on
  `LineFragment`. Block-level
  relative is exact; atomic inline-block/replaced relative is a separate known no-op. **Not silent:** a
  non-zero offset warns once per layout (`warn_relative_inline`, `inline_layout.rs`). A zero/absent offset
  stays quiet — that is the establish-a-containing-block idiom, and it works.

## HTML/CSS — replaced content

- ☐ **D3. Percentage `height` basis on replaced elements.** *Deferred (structural).* Needs a definite
  containing-block HEIGHT threaded through the layout chain; the engine is fundamentally single-axis, so
  a percentage height resolves against a 0 basis and is treated as auto. Logged (`replaced.rs`, "no
  basis; treating as auto"). Broad plumbing change, low frequency.

## HTML/CSS — inline and flow

- ☐ **E1. Full `vertical-align` keyword set.** *Medium–large.* **Only `super` and `sub` are implemented**
  (`baseline_shift_pt` in `gather_inline_runs`, `inline_layout.rs`, as an em-scaled baseline shift);
  `top`/`middle`/`bottom`/`text-top`/`text-bottom`/percentage/length all fall through to a 0 shift.
  Table cells are a separate mechanism (`table.rs` reads `vertical_align` for cell alignment) and are
  unaffected.
  *Audit note: the entry this replaced listed the whole keyword set as landed. It had not.*
- ☐ **E3. Margin-collapse edge cases** — empty-block collapse-through, clearance, `min-height`
  interaction. *Medium.* Collapse-through is **no longer silent**: an empty block's margins do not
  collapse through it (CSS 2.1 §8.3.1), so an empty `<div style="margin:40px 0">` between two paragraphs
  opens an 80pt gap where a browser gives 40pt — measured, warned once per layout
  (`warn_collapse_through`, `engine.rs`). Clearance and the
  `min-height` interaction are still silent; both need collapse state carried across the split point,
  which is the same plumbing this entry is about.
- ☐ **E4. A list marker before a block child is on its own line.** *Medium.* In `<li><p>Text</p></li>` the
  marker is on one line and the text is on the next, with the margin of the `<p>` between them; a browser
  puts the marker on the first line of the `<p>` (CSS 2.1 §12.5.1). Reason: `walk` in
  `crates/layout-css/src/counters.rs` inserts the marker as an inline text box at the start of the
  children of the list item, so before a block child it is in an anonymous block of its own. The fix
  places an outside marker beside the first line box of the list item, also when that line box is in a
  descendant block. Silent (no line). It shows in each frontend that gives a paragraph in a list item:
  the ODF reader (`testdata/snapshots/odf/sample.odt/p1.png`, both lists) and plain HTML.
- ☐ **E5. `background-clip: text`.** *Medium.* The background must paint only inside the glyphs of
  the text of the box (CSS Backgrounds 4, usually with `color: transparent` for gradient text). `bg_box`
  in `crates/layout-css/src/background.rs` does not know the keyword and uses the padding box, so the
  background paints as a full rectangle and transparent text does not show. The fix clips the
  background to the glyph outlines of the box, in each backend (raster, PDF, SVG). Silent (no line).

## HTML/CSS — tables

- ☐ **F8. A rowspan cell whose *spanned-into* row grows from baseline does not re-grow.** *Deferred
  (localized).* Needs the cross-row baseline re-solve the table design deliberately avoids. Low value, high complexity. (Same issue as I6.)
- ☐ **F9. Repeat `<tfoot>` on every page a table spans.** *Medium.* Only `<thead>` repeats: a
  `table-footer-group` is laid out once, at the end of the table. Needs a footer top on the table
  fragment like `header_bottom` (`fragment.rs`) and a reservation for the footer rows in
  `split_table_for_page` (`split.rs`).

## HTML/CSS — web fonts

- ☐ **G1. Synthetic bold/oblique** for an `@font-face` family supplying one variant. *Medium.* This is
  about `@font-face` families only: the bundled substitutes ship real bold/italic/bold-italic faces.
- ☐ **G2. `unicode-range` subsetting.** *Medium.* The whole face is used for every rune. The descriptor
  is **not** parsed into `FontFace` — it is recognized and reported, not honoured. It reaches
  `Stylesheet::unsupported` and is logged once by a caller holding a logger, so the wrong-face case is at
  least explicable. *Audit note: an earlier entry called this "captured-but-ignored", which overstated
  it — nothing captured it.*
- ☐ **G3. `font-display`.** *Small.* No async loading exists in synchronous layout, so this is likely a
  documented no-op kept permanently. Reported alongside G2 so an author can tell which of the two
  descriptors was honoured — neither is, and the log now says so.
- ☐ **G4. Variable-font axes** (`font-variation-settings` → default instance). *Large.* No `fvar`
  handling exists.
- ☐ **G5. `local()` beyond `DiskFontProvider`** — no OS font-store enumeration. *Medium*
  (platform-specific).
- ☐ **G6. Content-addressed fetch cache.** *Small (perf).* `FaceCache` is keyed `(family, style)`
  (`crates/layout-font/src/cache.rs`), so one file is fetched per style.
- ☐ **G7. Font collections in `OpenOptions::fallback_font_dir`.** *Medium.* The fallback directory skips
  `.ttc`/`.otc` files with a log (`dir_fallback_faces`, `cache.rs`). Serving each face of a collection
  needs a face-index API in the parser (`Face::load_sfnt` reads only the first face of a collection)
  and collection-face embedding in the PDF writer (it embeds a collection as its first face; rule
  `pdf-font-model` in [port/PORTING.md](port/PORTING.md)).
- ☐ **G8. Fallback directory loads under the cache lock.** *Small (perf).* On the first glyph miss,
  `dir_fallback_faces` reads and parses every file in the directory while it holds the `state` mutex of
  `FaceCache`, so other `resolve`/`resolve_fallback` calls on that cache block while large CJK files load. Candidates: parse
  each file lazily, only when the earlier files lack the glyph, or load outside the lock.
- ☐ **G9. Fallback directory is parsed once per document.** *Small (perf).* Each document's
  `FaceCache` parses the `fallback_font_dir` fonts again on its first glyph miss
  (`dir_fallback_faces`, `cache.rs`). A server that renders many documents with CJK text would gain
  from a process-wide cache of parsed faces, keyed by path and modification time.
- ☐ **G10. Bundled Greek/Cyrillic covers WGL4 only.** *Small.* `script_fallback` (`crates/font/src/standard.rs`) sends all of
  U+0370-03FF and U+0400-04FF to the bundled Go fonts, but those fonts cover the WGL4 repertoire,
  not the full blocks: a 2026-11-06 probe found 158 of the 256 Cyrillic code points missing (from
  U+0460 on, the historic letters and the letters of non-Russian languages). A missing letter goes
  on to the fallback directory and the installed fonts; in bundled mode with no directory it is
  drawn as `.notdef` with a log. Needs a wider OFL face.
- ☐ **G11. GPOS mark placement in CSS vertical writing modes.** *Small.* The CSS vertical line
  emitter (`layout_inline_vertical`, `inline_layout.rs`) does not add a glyph's `x_shift_pt` to its
  position, so a sideways Arabic glyph in `writing-mode: vertical-*` loses its `harfrust` mark placement (the dot sits
  at its base's pen). Horizontal CSS lines, margin boxes and SVG text apply it.
- ☐ **G12. Share installed font faces across documents (`FaceStore`).** *Medium (memory).* Each
  document's `FaceCache` reads and holds its own copy of each installed font file that it uses.
  `OpenOptions::system_font_provider` can be shared, but it gives bytes, not parsed faces. Measured
  2026-12-18: a document that uses Apple Color Emoji holds about 191 MB (its `sbix` table), so a host
  that keeps N such documents open holds N copies. Design, with no process-wide state: move the
  provider part of the cache state (the faces by file identity, the byte count and the budget of
  `OpenOptions::installed_font_budget`) into a `pub struct FaceStore` behind a mutex; add
  `OpenOptions::face_store(Arc<FaceStore>)` and `FaceCache::with_store`. The `@font-face` rules and
  the fallback answers stay per document. The host owns the `Arc`, so a font is held once per store,
  and the budget applies to all documents of the store. The store maps a file identity
  (`SystemFontProvider::locate`) to a face, so a second document does not read the file again; a
  provider without `locate` falls back to the content compare. Owner decision 2026-12-19: not now.

## HTML/CSS — grid

- ☐ **I1. Named-LINE placement** (`grid-column: start/end` referencing `[name]`s). *Deferred (Medium).*
  Needs new machinery: `TrackList` has no named-line storage and placement never resolves a line name.
  *Audit note: a `LineKind::Name` placement kind DOES exist in `crates/css/src/grid.rs` — it carries grid-AREA names,
  which resolve at placement. The gap is the track-list side, not the parser as the old entry implied.*
- ☐ **I2. Flow-axis-locked auto-placement** (definite flow-axis line + auto cross axis honours the span,
  ignores the start line). *Deferred (Small)* — a documented, non-overlapping simplification:
  `Placer::auto_place` (`crates/layout-css/src/grid.rs`) scans the locked line from 0 rather than
  continuing the sparse cursor.
  **Deliberately NOT logged.** Unlike the other degradations here, this always produces a valid,
  non-overlapping placement and differs from a browser only in WHICH free slot a sparse locked item
  lands in. There is no runtime test for "this diverged" short of running the browser algorithm — which
  is the fix — so a log would fire on every sparse locked item and tell the author nothing actionable.
  `dense` resets to the origin anyway, which is spec-correct, so only sparse diverges at all.
- ☐ **I6. Rowspan cell whose spanned-into row grows from baseline** — same as F8.
- ☐ **I7. `subgrid`** (degrades to `none`; the caller logs). *Large.*
- ☐ **I8. `repeat(auto-fill/auto-fit)` empty-track collapse is approximate.** *Medium.*

## PDF — feature gaps

- ☐ **K1. Scan filters** — ◐ in progress. JBIG2 is **done** (`hayro-jbig2`).
  **JPX/JPEG2000 remains blocked:** no JPX decoder is a dependency, and writing one is out of
  proportion to the demand. A new decoder must obey [DEPENDENCIES.md](DEPENDENCIES.md): pure Rust and
  a permissive licence, so a C decoder is not an option.
- ☐ **K2. Tiling patterns (PatternType 1)** — skipped and logged today. *Medium.* The log is in
  `crates/raster/src/page.rs` ("unsupported /PatternType … (only shading patterns)").
- ☐ **K3. Higher-fidelity Coons/tensor patches (Types 6/7)** — bicubic boundary vs. the current
  bilinear-corner approximation. *Medium.*
- ☐ **K4. Luminosity soft masks (`/SMask` in ExtGState) + transparency groups.** *Large.* The interpreter
  tracks the `/SMask` state (including explicit `/None`) and reports what it cannot resolve; what is
  missing is the rendering.
- ☐ **K5. Encryption: non-empty user/owner passwords, per-stream `/Crypt` overrides, `/Perms`
  validation.** *Medium.* Only empty-password documents authenticate today (`crates/pdf/src/crypt.rs`).
- ☐ **K6. Base-14 residuals** — weighted/slanted substitutes ship (bold/italic/bold-italic Heros,
  Termes, and a bold Inconsolata), and a caller-supplied `FontProvider` resolves Symbol/ZapfDingbats.
  Remaining: a bundled OFL Symbol look-alike for the no-provider case (those runs are skipped today),
  AFM tables for exact base-14 advances when a PDF omits `/Widths`, and synthetic emboldening for a
  family missing a real variant. *Medium.* See `docs/PDF.md`.

## DOCX

- ☐ **M5. Embedded fonts** — de-obfuscate `word/fonts/*`, which also fixes bold/italic. *Medium.* DOCX
  additionally resolves bundled-only today: the `OsFontProvider` seam exists and the other reflow
  formats install it (`default_font_provider`), but `docx_document` (`crates/omnidoc/src/document.rs`)
  does not.
- ☐ **M6. Notes that the render does not place as Word does** — restart `eachPage`, footnotes
  `beneathText`, number formats past the common ones, `customMarkFollows`, the run style of the
  mark in a note, notes of a header or text box, widow control of the last note of a page.
  *Medium.* See `docs/DOCX.md`.
- ☐ **M7. Comments in a margin area** — Word's print view shows balloons in an added margin; the
  render lists the comments after the endnotes. Replies are not threaded; a comment with no
  reference is not listed (logged); the range is not shaded. *Medium.* See `docs/DOCX.md`.

## XLSX editor

- ☐ **X1. Sheet rename does not rewrite most references.** *Medium.* `SheetEdit::set_name` rewrites
  only the renamed sheet's own built-in local names (`_xlnm._FilterDatabase`, `Print_Area`,
  `Print_Titles`). Excel also rewrites the old name in every cell formula, other defined names,
  pivot cache sources, and conditional-format or validation formulas. Here they keep the old name
  and point at a sheet that no longer exists. `rename_sheet_refs` (`crates/xlsx/src/edit/sheet.rs`, boundary-aware, skips string
  literals) does the rewrite and can be applied to those.
- ☐ **X2. Rows hidden by default are not read.** *Low.* `sheetFormatPr zeroHeight="1"` hides
  every row by default, so a row with no `<row>` element is hidden. `Sheet::hidden_rows` and
  `SheetEdit::row_hidden` report only rows with `hidden="1"`, so such a sheet reads as showing
  its unlisted rows. The flag is kept on save. Excel writes it when most rows of a sheet are
  hidden.

## XLS reader (`crates/xls`)

- ☐ **L1. Number formats beyond dates and percents show as General.** *Medium.* `Cell::text`
  goes through the formatter shared with `crates/xlsx` (`omnidoc_xlsx::numfmt`), which models date,
  time, and percent codes only. `#,##0.00` shows `1234.5`, not `1,234.50`; currency, thousands
  separators, fixed decimals, sections, and literals are not applied. The same gap applies to
  `.xlsx`. A fix in `numfmt` fixes both readers.
- ☐ **L2. Formula source text is not decoded.** *Low.* `Cell::formula` is `""` for `.xls`: the
  reader keeps the cached value but does not turn BIFF8 `ptg` tokens back into text (about 90
  token kinds, the built-in function table, `EXTERNSHEET`/`SUPBOOK` for 3-D references, and
  `SHRFMLA`/`ARRAY` for shared formulas). A `.xls` → `.xlsx` conversion carries values, not
  live formulas.
- ☐ **L3. Workbook parts not read.** *Low.* Defined names (`NAME`, which also needs `ptg`
  decoding), hyperlinks (`HLINK`), cell notes (`NOTE`/`TXO`/`OBJ`), conditional formats
  (`CF`/`CONDFMT`), data validation, and autofilters are skipped without a log (the reader has
  no logger). The cell grid and sheet facts are complete without them.
- ☐ **L4. Encrypted workbooks.** *Low.* A `FILEPASS` record gives `omnidoc_xls::Error::Encrypted`, including
  the RC4 "VelvetSweatshop" default password Excel uses for write-protected files. Decryption is
  not implemented.

## ODF reader (`crates/omnidoc/src/odf.rs`)

- ☐ **O1. No ODF writer.** *Medium.* `odt`, `ods` and `odp` are input only (`UnsupportedOutput`). The work
  that needed them (text extraction for the mail index) needs no writer, and a writer is a separate feature.
- ☐ **O2. Flat ODF (`fodt`, `fods`, `fodp`) is not read.** *Low.* It is one XML file, not a zip, so it has no
  `content.xml` and detection needs an XML sniff. No caller has asked for it.
- ☐ **O3. Styles of runs and paragraphs are not read.** *Large.* Fonts, colours, sizes, bold and italic from
  `office:automatic-styles` and `styles.xml` need a style reader with inheritance. A converted ODF has the
  structure and the text, not the look. One log line for each document says so.
- ☐ **O4. Hidden sheets are kept visible.** *Low.* A sheet hidden by `table:display="false"` is in the
  output (with a log line), because the hidden state is a style and the text should be found. A caller that
  wants to hide it has no option to do so.
- ☐ **O5. Speaker notes are skipped.** *Low.* `presentation:notes` has the text of a talk. The PPTX frontend
  does not read notes either; both need a place for notes in the output model.
- ☐ **O6. Presentation header, footer and date declarations, and master pages.** *Medium.* The declarations
  are skipped with a line, and master pages (where the placeholders live) are read only for the page size.
  The text of a slide header or footer is not in the output.
- ☐ **O9. Outline numbering.** *Low.* A heading has no number from the outline numbering of the document
  (`text:outline-style`); only the heading text is given, with one counted line. The number needs the
  counters of each level and the prefix, suffix and level display of the outline style.
- ☐ **O10. Other ODF types.** *Low.* Graphics (`odg`), chart (`odc`), formula (`odf`), text-master (`odm`)
  and database (`odb`) are `Unknown`. The spec for the work named only text, spreadsheet and presentation.
- ☐ **O11. Sections with a condition.** *Low.* A section with `text:display="condition"` is given, with one
  counted line: its `text:condition` is a formula of the user fields of the document, which the reader does
  not evaluate.
- ☐ **O12. Print headers of spreadsheets.** *Low.* The headers and footers of the master pages of a
  spreadsheet are skipped, with one counted line. They hold print fields (the sheet name, the page
  number), not text of the sheets; a caller that wants them has no option to get them.

## Pagination — structural

- ☐ **N1. Mid-box splitting** — ◐ in progress. Most of it landed: pagination splits a nested spine, a
  table row through its cells, and a mid-block forced break, and `<thead>` repeats on continuation pages.
  What remains:
  - ☐ **N1d. Mid-flex-item / mid-grid-item splitting.** *Very large; recommend permanent deferral.*
    Requires the fragmentainer to reach into flex line sizing and grid track sizing, since
    `flex-grow`/`stretch`/`fr` size items collectively and would have to be re-solved per fragmentainer.
    Already an owner-signed deferral, and the case with the least real-world demand.
- ☐ **N4. Per-page float distribution.** *Medium.*
- ☐ **N7. `@page`-level declarations on margin boxes.** *Small.* Margin boxes inherit the root
  element's font and color (`set_margin_base`, `marginbox.rs`), but a font or color declared on
  `@page` itself is not applied: `UsedPage` does not carry those declarations.
- ☐ **N8. `break-*: avoid` between nested blocks, and keep-with-next for headings.** *Medium.* The
  avoid keep (`break_avoid_between`, `paginate.rs`) runs only between top-level blocks; a block split
  at a child boundary (`split_mixed_block`, `split.rs`) ignores it, and the UA sheet (`crates/html/src/ua.css`) sets
  no `break-after: avoid` on `h1`–`h6`. So a heading inside a section can end a page alone (§38 "The
  block control" of the htmldoc specimen). Needs the avoid chain in the mixed-block splitter and a heading default.
