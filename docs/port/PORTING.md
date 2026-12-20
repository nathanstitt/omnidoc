# Porting notes

> **Historical record.** The port is complete (cut-over 2026-12-05). At cut-over we deleted the Go
> code, the Go recorders and the differential tests. Thus the commands and the file paths below
> that name `pkg/`, `cmd/`, `rust/`, `OMNIDOC_RECORD_DIR` or `raster-bench` are historical. A path
> under `rust/crates/` is now under `crates/`. The section "Follow-ups (after parity)" is the live
> list of work after the port. Keep it up to date.

The contract is [PARITY-CONTRACT.md](PARITY-CONTRACT.md). This file has only what a reviewer needs.

## Item correspondence

| Go | Rust | State |
| --- | --- | --- |
| `pkg/internal/render` `device.go`, `paint.go`, `color.go`, `matrix.go`, `path.go`, `blend.go` | `crates/render` | Ported |
| `pkg/internal/render/vertex.go` | `crates/render/src/vertex.rs` | Ported (the vertices and the tangents of a path, for SVG markers) |
| `pkg/internal/raster` `device.go`, `stroke.go`, `blend.go`, `geom.go` | `crates/raster` (`RasterDevice`) | Ported on `vello_cpu` |
| `pkg/internal/raster` `page.go`, `image.go`, `shading.go`, `shading_mesh.go`, `pkg/internal/pageres`, `filter/jbig2decode.go` | `crates/raster` `page.rs`, `image.rs`, `shading.rs`, `mesh.rs` | Ported. `NewRegion` (sub-region render) and cancellation by context are not |
| vendored `filter/jbig2`, `image/jpeg` | `hayro-jbig2` 0.4, `zune-jpeg` 0.5 | Replaced |
| `golang.org/x/image/vector`, `srwiley/rasterx` | `vello_cpu` 0.4 | Replaced |
| `pkg/internal/filter` `filter.go`, `ascii.go`, `flate.go`, `lzw.go`, `predictor.go`, `ccitt.go`, `ccitt_tables.go` | `crates/filter` | Ported. The CCITT tables are generated from the Go file |
| `pkg/internal/filter/jbig2decode.go` | — | Not ported. It belongs to the image path (`raster/image.go`) and will use `hayro-jbig2` |
| `pkg/internal/filter/testhook.go` (`SetMaxDecodedSizeForTest`) | `decode_with_limit` | Replaced: the limit is a parameter |
| `compress/zlib`, `compress/flate` | `miniz_oxide` 0.8 (core API) | Replaced |
| `pkg/pdf` (all files) | `crates/pdf` | Ported |
| `pkg/internal/font` `program.go`, `font.go`, `simple.go`, `type0.go`, `encoding.go`, `tounicode.go`, `errors.go`, `standard/` | `crates/font` | Ported |
| `pkg/internal/font` `family.go`, `sfnt.go` (`LoadSFNT`), `notdef.go`, `bullet.go`, `woff*.go`, `colr*.go`, `bitmap.go` | `crates/font` `face.rs`, `bullet.rs`, `woff.rs`, `colr.rs`, `bitmap.rs` | Ported |
| `andybalholm/brotli`, `compress/zlib`, `image/png` (in fonts) | `brotli-decompressor` 5, `miniz_oxide`, `png` | Replaced |
| `pkg/internal/content` (all files) | `crates/content` | Ported |
| `pkg/internal/css` (all files) | `crates/css` | Ported. One module for each Go file; `color.rs` has `color.go`, `colorspace.go`, `colormix.go`; `page.rs` has `pagesize.go`; `apply.rs` has `applyDeclaration` and `shorthand.go`; `style.rs` has `ComputedStyle` |
| `pkg/internal/html` (all files) | `crates/html` | Ported. `ua.go` is `ua.css` and `ua_stylesheet()` |
| `golang.org/x/net/html` | `html5ever` 0.40 | Replaced |
| `pkg/internal/filtereffects` | `crates/filtereffects` | Ported. `Function` (a struct with a kind) is an enum |
| `pkg/internal/layout` (`page.go`, `borderradius.go`, `gradient.go`) | `crates/layout` | Ported. `Item` (a struct with a kind and each payload) is an enum |
| `pkg/resource` `loader.go`, data URLs of `http.go` | `crates/resource` | Ported, with a Go defect not copied (see "DirLoader with a relative base"). The loader has no context (see "Cancellation") |
| `pkg/resource` `http.go` (`HTTPLoader`), Go `net/http` client redirects, `x/net/http/httpproxy` | `crates/resource` `http.rs` (`HttpLoader`, `redact`), `proxy.rs` (`ProxyConfig`, `ProxyFunc`) | Ported with `ureq` 2.12 and `rustls` (owner decision, 2026-12-05), with Go defects not copied (see "HTTP loader"). Cancellation by context is not ported |
| Go `net/url` (`Parse`, `ResolveReference`, `String`, `EscapedPath`, `Userinfo`), `net/netip.ParseAddr` | `omnidoc_resource::url` | Ported for the parts the loader uses; `String` is `Display` |
| `pkg/internal/layout/font` | `crates/layout-font` | Ported |
| `adrg/sysfont` | `fontdb` 0.23 | Replaced |
| `pkg/internal/layout/inline` (all files) | `crates/inline` | Ported |
| `textlayout/harfbuzz` | `harfrust` 0.16 | Replaced |
| `golang.org/x/text/unicode/bidi` | `unicode-bidi` 0.3 (levels only; the order is ported) | Replaced |
| `textlayout/unicodedata`, `unicode` tables (grapheme classes, Extended_Pictographic, mirrors, scripts) | `crates/inline/src/tables.rs`, written by Go `TestWritePortTables` | Reproduced from the Go tables |
| `pkg/internal/layout/cssbox` | `crates/layout-css` `boxtree.rs` | Ported |
| `pkg/internal/layout/css` `build.go`, `anon.go`, `counters.go`, `tablefix.go`, `itemfix.go`, the classification of `control.go` | `crates/layout-css` `build.rs`, `anon.rs`, `counters.rs`, `fixup.rs`, `control.rs` | Ported (box generation) |
| `pkg/internal/layout/css` `fragment.go`, `block.go`, `inline.go`, `measure.go`, `floats.go`, `positioning.go`, `baseline.go` (first baseline), `replaced.go`, `image.go`, `control.go`, `background.go`, `boxshadow.go`, `filter.go`, `canvasbg.go`, `flex.go`, `table.go`, `tableborder.go`, `grid.go`, `grid_track.go`, `grid_place.go` | `crates/layout-css` `fragment.rs`, `engine.rs`, `flex.rs`, `table.rs`, `grid.rs`, `inline_layout.rs`, `floats.rs`, `geom.rs`, `replaced.rs`, `images.rs`, `control.rs`, `background.rs` | Ported |
| `pkg/internal/layout/css` `paginate.go`, `pagemodel.go`, `fragmentpage.go`, `tablepage.go`, `flexgridpage.go`, `marginbox.go`, `runningelement.go`, `stringsnapshot.go`, `cropmarks.go` | `crates/layout-css` `paginate.rs`, `split.rs`, `marginbox.rs` | Ported |
| `pkg/internal/layout/css` `svg.go` (SVG content of a box) | `crates/layout-css` `svg.rs` | Ported |
| `pkg/internal/svg/filter` | `crates/svg-filter` | Ported |
| `pkg/internal/svg` `length.go`, `transform.go`, `viewbox.go`, `arc.go`, `pathdata.go`, `shapes.go` | `crates/svg` `geom.rs`, `arc.rs`, `pathdata.rs`, `shapes.rs` | Ported |
| `pkg/internal/svg` `xml.go`, `index.go` | `crates/svg` `doc.rs`, `index.rs` | Ported; the XML reader is `quick-xml` |
| `encoding/xml` (SVG) | `quick-xml` | Replaced |
| `pkg/internal/svg` `cascade.go`, `hints.go`, `cssnode.go`, `style.go`, `color.go` | `crates/svg` `cascade.rs`, `style.rs` | Ported. `HostContext.Parent` (a `css.Node`) is a list of ancestors |
| `pkg/internal/svg` `svg.go`, `paintserver.go`, `stops.go`, `gradient.go`, `pattern.go`, `clippath.go`, `mask.go`, `marker.go`, `use.go`, `filter.go`, `filterprims.go`, `filterfunc.go`, `dropshadow.go`, `text.go` | `crates/svg/src/scene` | Ported. The Go `Document` is `Scene` |
| `pkg/internal/svg/draw` | `crates/svg-draw` | Ported |
| `pkg/internal/hevc` | `crates/hevc` | Ported (serial decode of WPP and tiles) |
| `pkg/heif` | `crates/heif` | Ported (serial decode of grid tiles) |
| `pkg/internal/cfb` | `crates/cfb` | Ported |
| Go `archive/zip` (reading) | `crates/zip` | Ported: the parts omnidoc uses |
| `pkg/omnidoc` `format.go`, `detect.go` | `crates/omnidoc` `format.rs`, `detect.rs`, `gzip.rs` | Ported |
| `pkg/omnidoc` `omnidoc.go`, `open.go`, `html_backend.go` (HTML), `reflow_backend.go` (render), `pdf_backend.go` (render) | `crates/omnidoc` `document.rs`, `error.rs` | Ported for HTML and PDF, and `OpenURL` (`Document::open_url`). `RasterizePageRegion` and cancellation are not ported (owner decisions; see "Region rendering" and "Cancellation") |
| `pkg/omnidoc` `text_frontend.go`, `csv_frontend.go`, `image_frontend.go`, `svg_frontend.go`; `encoding/csv` (the `LazyQuotes` path); the header readers of `image/png`, `image/jpeg`, `image/gif`, `x/image/webp` (`riff`, `vp8`, `vp8l`); `compress/gzip` (read) | `crates/omnidoc` `frontends.rs`, `image_config.rs`, `gzip.rs`; `omnidoc_heif::config` | Ported |
| `pkg/omnidoc` `markdown_frontend.go`; `pkg/internal/markdown` | `crates/omnidoc` `markdown.rs` | Ported. `goldmark` is replaced by `comrak`; the nesting limit and the style sheet are ported |
| `pkg/xlsx` reader (`xlsx.go`, `parse.go`, `styles.go`, `value.go`, `colwidth.go`, `coords.go`, `formula.go`, `cf.go`, `comments.go`, `hyperlinks.go`, `autofilter.go`, `rels.go`); `pkg/internal/numfmt` | `crates/xlsx` (`omnidoc-xlsx`) | Ported as a public crate (tinycld uses it) |
| `pkg/xlsx` editor (`edit.go`, `edit_sheet.go`, `edit_styles.go`, `internal/xmlpart`, `cf.go`, `comments.go`, `hyperlinks.go`, `autofilter.go`, `pivots.go`) | `crates/xlsx/src/edit/` (`File`, `SheetEdit`, `StylePatch`); `crates/zip/src/writer.rs` | Ported, with the write half of `cf.go`, `comments.go`, `hyperlinks.go`, `autofilter.go` (`edit/features.rs`) and `pivots.go` (`edit/pivots.rs`) |
| `pkg/omnidoc` `xlsx_frontend.go` | `crates/omnidoc` `xlsx.rs`; `OpenOptions::sheets` (Go `WithSheets`); `ErrorKind::SheetNotFound` | Ported |
| `pkg/xls` (`xls.go`, `record.go`, `workbook.go`, `sheet.go`, `styles.go`, `codepage.go`) | `crates/xls` (`omnidoc-xls`): `open`, `open_bytes`, `is_xls`, `Error` | Ported as a public crate. The code pages are `encoding_rs`, and `charmap.rs` (generated from `x/text`) for the DOS code pages that `encoding_rs` does not have. Cancellation by context is not ported |
| `pkg/omnidoc` `xls_frontend.go` | `crates/omnidoc` `xlsx.rs` (`xls_workbook_html`), `Format::Xls` in `document.rs` | Ported |
| `pkg/internal/epub`; `pkg/omnidoc` `epub_frontend.go` | `crates/omnidoc` `epub.rs` (`Book`, `book_to_html`, `EpubLoader`); `Format::Epub` in `document.rs` | Ported. The OPF and container are read with `omnidoc_xml::unmarshal::root` |
| `pkg/internal/pptx`; `pkg/omnidoc` `pptx_frontend.go` | `crates/omnidoc` `pptx.rs` (`Presentation`, `presentation_to_html`); `Format::Pptx` in `document.rs` | Ported. The parts are streamed with `omnidoc_xml::decoder::Decoder` |
| Go `path` (`Clean`, `Join`, `Dir`, `Base`, `Ext`) | `omnidoc_zip::path` (the XLSX copies use it) | Ported |
| Go `net/http.DetectContentType` | `crates/omnidoc/src/sniff.rs` (`detect_content_type`, private) | Ported |
| Go `xml.Decoder.Token` (the checks over `RawToken`) | `omnidoc_xml::decoder::Decoder` | Ported |
| `encoding/xml` `Unmarshal`, `beevik/etree` (XLSX, EPUB) | `quick-xml` and `crates/xml` (`omnidoc-xml`: `dom.rs`, `unmarshal.rs`; `omnidoc_xlsx::dom` re-exports `dom`) | Replaced. `unmarshal.rs` keeps the `Unmarshal` rules that change a result |
| `time.Time` (the date arithmetic of `numfmt`) | `crates/xlsx/src/time.rs` (`omnidoc_xlsx::DateTime`) | Rewritten: the proleptic Gregorian calendar with checked arithmetic (rule `no-go-int-wrap-time`) |
| `pkg/internal/layout/paint` | `crates/layout-paint` | Ported |
| `pkg/internal/boxwalk`, `pkg/internal/csvwrite`; `pkg/omnidoc` `csvwrite_backend.go` | `crates/omnidoc/src/write/` (`boxwalk.rs`, `csv.rs`): `Document::write_csv`, `write_tsv`, `CsvOptions` | Ported |
| `pkg/internal/rtfwrite`, `pkg/internal/imageconv`; `pkg/omnidoc` `rtfwrite_backend.go` | `crates/omnidoc/src/write/rtf.rs`: `Document::write_rtf`, `RtfOptions`; `write/imageconv.rs` (`decode_config`, `transcode_to_png`); the reflow renderer keeps the loader of its source (Go `reflowResources`) | Ported |
| `pkg/docx` writer (`write.go`, `write_body.go`, `write_parts.go`) | `crates/docx/src/write.rs`: `Document::to_bytes`, `save`, `add_image`, `default_styles`; `ErrorKind::InvalidDocument`, `TooLarge` | Ported as a public API of `omnidoc-docx`. Cancellation by context is not ported |
| `pkg/internal/svgwrite`; `pkg/omnidoc` `svgwrite_backend.go` (`WriteSVG`, `paintVector`) | `crates/omnidoc/src/svgwrite.rs` (`SvgDevice`, a `Device`; the crate `omnidoc-svgwrite` until phase 4, merged into `omnidoc`, its one user); `Document::write_svg`, `SvgOptions` in `crates/omnidoc/src/document.rs` | Ported. Cancellation by context is not ported |
| `pkg/internal/pdfwrite`; `pkg/omnidoc` `pdfwrite_backend.go` (`WritePDF`) | `crates/pdfwrite` (`omnidoc-pdfwrite`: `write_document`, `Options`, `PageDevice`, a `Device`); `Document::write_pdf`, `PdfOptions` in `crates/omnidoc/src/document.rs` | Ported, with Go defects not copied (see "PDF writer"). `PDFOptions.Print` and `BundledFonts` are not ported (Go `WritePDF` does not read them). Cancellation by context is not ported |
| `pkg/internal/epubwrite`; `pkg/omnidoc` `epubwrite_backend.go` | `crates/omnidoc/src/write/epub.rs`: `Document::write_epub`, `EpubOptions`. `omnidoc_zip::Writer::add_stored` writes the stored `mimetype` entry | Ported. Cancellation by context is not ported |
| `pkg/internal/pptxwrite`; `pkg/omnidoc` `pptxwrite_backend.go` | `crates/omnidoc/src/write/pptx.rs`: `Document::write_pptx`, `PptxOptions` | Ported. Cancellation by context is not ported |
| `pkg/internal/xlsxwrite`; `pkg/omnidoc` `xlsxwrite_backend.go` | `crates/omnidoc/src/write/xlsx.rs`: `Document::write_xlsx`, `XlsxOptions` | Ported. Cancellation by context is not ported |
| `pkg/internal/docxwrite`; `pkg/omnidoc` `docxwrite_backend.go` | `crates/omnidoc/src/write/docx.rs`: `Document::write_docx`, `DocxOptions`; it builds an `omnidoc_docx::Document`. The helpers that the RTF and DOCX writers share are in `boxwalk.rs` (`paragraph_runs`, `strip_marker_runs`, `container_is_ordered`, `collapse_ws`) | Ported. Cancellation by context is not ported |
| `pkg/internal/htmlwrite`; `pkg/omnidoc` `htmlwrite_backend.go` | `crates/omnidoc/src/write/html.rs`: `Document::write_html`, `HtmlWriteOptions`; `html::write` with the XHTML mode for the EPUB writer | Ported |
| `pkg/internal/extract`; `pkg/omnidoc` `pdf_backend.go` (`cssboxRoot`, `dataURILoader`) | `crates/omnidoc/src/extract/` (`collect.rs`, `words.rs`, `bidi.rs`, `blocks.rs`, `tables.rs`, `images.rs`, `lower.rs`); `Renderer::Pdf { root }` (a `OnceLock`) and `DataUriLoader` in `document.rs`; `PageResources::with_log_prefix` in `crates/raster` | Ported, with Go defects not copied (see "PDF structure extraction") |
| `pkg/omnidoc` `convert.go` (`ConvertOptions`, `Convert`, `ConvertFile`, `Document.Write`) | `crates/omnidoc/src/convert.rs`: `convert`, `convert_file`, `ConvertOptions`, `Document::write`; `PdfOptions::print`, `SvgOptions::page` | Ported. `ConvertOptions.HTML` (a list of options) is `open: OpenOptions`. An http(s) input is fetched with `Document::open_url`. Cancellation by context is not ported |
| Go `*os.PathError` text (`os.ReadFile`, `os.Create`, `os.WriteFile`, `os.MkdirAll`) | `std::fs`; the `std::io::Error` is the `source()` of the omnidoc error | Not reproduced (owner decision, 2026-12-05: error text need not match Go). The Go `os` texts are removed |
| `pkg/crop`; the Catmull-Rom path of `x/image/draw` (`Kernel.Scale` with `scaleX_RGBA`, `scaleX_NRGBA`, `scaleY_RGBA_Src`) | `crates/omnidoc/src/crop.rs` (`omnidoc::crop`: `rect`, `scale`, `scale_rect`, `Options`, `Strategy`, `Weights`, `Rect`); `ErrorKind::InvalidSize` (Go `crop.ErrInvalidSize`) | Ported. `Weights` has `Option<f64>` in place of pointers; sizes are `u32` |
| `pkg/omnidoc` `image_backend.go` (`WriteImage`, `WriteImageRect`, `EncodeImage`, `EncodeImageRect`); `pkg/internal/webp` `Encode` | `crates/omnidoc/src/image_out.rs`: `Document::write_image`, `write_image_rect`, `encode_image`, `encode_image_rect`, `ImageOptions` | Ported |
| `image/png`, `image/jpeg` (encoding), `HugoSmits86/nativewebp` | `png` 0.18, `image` 0.25 (JPEG encoder), `image-webp` 0.2 (lossless encoder) | Replaced |
| `pkg/internal/markdownwrite`; `pkg/omnidoc` `markdown_backend.go`, `image_export.go` | `crates/omnidoc/src/write/` (`markdown.rs`, `images.rs`): `Document::write_markdown`, `write_text`, `MarkdownOptions` | Ported, with two Go defects not copied (see "Structure writers") |
| — | `crates/html-bench` | New: times the HTML pipeline on one file (`--by-kind` for a profile). Go side: `pkg/omnidoc/htmlbench_test.go` |
| `golang.org/x/image/colornames` | the table in `crates/css/src/color.rs` | Replaced (149 names, written out by a Go test) |
| `strconv.ParseFloat`, `strconv.FormatFloat` (`%g`), `strconv.Atoi`, `strings.ToLower`, `strings.ToUpper`, `strings.EqualFold`, `strconv.Quote` | `omnidoc_xml::number` (`parse_float`, `parse_float_or_inf`, `format_g`), `omnidoc_xml::case` (`to_lower`, `to_upper`, `equal_fold`), `str::parse::<i64>` (with `IntErrorKind` where the reader keeps the limit of an overflow), `{:?}` for quoting; in CSS, `crates/css/src/number.rs` and the ASCII case functions of `str` | The float grammar and the simple case mapping are reproduced where other crates use them. `str::parse::<i64>` has the `Atoi` grammar. Quoting is Rust `{:?}` (owner decision, 2026-12-05: error text need not match Go). CSS text no longer uses them: the CSS number grammar and ASCII case (rules `css-number-grammar`, `css-keyword-ascii-case`) |
| `textlayout` fonts | `skrifa` 0.50 | Replaced |
| `cmd/omnidoc` (`main.go`, `args.go`, `convert.go`, `crop.go`, `rasterize.go`) | `crates/omnidoc-cli` (the binary `omnidoc`): `main.rs`, `convert.rs`, `rasterize.rs`, `crop.rs` | Ported, with Go defects not copied (see "Command line") |
| Go `flag` (the parts the command uses), `strconv.ParseInt(s, 0, 64)`, `ParseBool`, `filepath.Rel` | `clap` (derive); `convert.rs` `rel` | Replaced by `clap` in phase 4 (2026-12-06): `--name` only, decimal numbers (see "Command line") |
| `pkg/internal/function` (all files) | `crates/raster/src/function` (the crate `omnidoc-function` until phase 4; merged into `omnidoc-raster`, its one user) | Ported. `Func` (an interface with five implementers) is the enum `Function` |
| `math.Pow`, `Sin`, `Cos`, `Atan2`, `Log`, `Log10` | `libm` crate | Replaced. Not the platform C library, so a result is the same on each platform |
| `crypto/md5`, `crypto/sha256`, `crypto/sha512`, `crypto/aes` | `md-5`, `sha2`, `aes` (RustCrypto) | Replaced. CBC and RC4 are written in `crypt.rs` |

`crates/raster-bench` and Go `pkg/omnidoc/devicerecord_test.go` are port scaffolding (parity unit 2).
Go `pkg/internal/filter/portcases_test.go` records the cases that
`crates/filter/tests/differential.rs` replays. Go `pkg/pdf/portcases_test.go` records the dumps
that `crates/pdf/src/differential.rs` compares.

## Test correspondence

| Go test file | Rust tests |
| --- | --- |
| `render/matrix_test.go` (8), `render/path_test.go` (5) | `crates/render/src/matrix.rs`, `path.rs` (same names) |
| `raster/blend_test.go` `TestSeparableBlendMath` | `crates/render/src/blend.rs` `separable_values` |
| `raster/device_test.go` (8), `group_test.go` (5), `clipmask_test.go` (5), `blend_test.go` (3), `offscreen_test.go` (4), `stroke_test.go` (8), `drawglyph_test.go` (1) | `crates/raster/tests/device.rs` (same names in snake case) |
| `filter/filter_test.go` (10) | `crates/filter/tests/filter.rs` (same names in snake case, and 3 new tests of the error kinds and the limit) |
| `filter/ccitt_test.go` (10) | `crates/filter/tests/differential.rs` `ccitt_cases`. The Go tests are round trips through a test encoder; the 2738 committed cases hold the output of that encoder for each test image and parameter set, with the Go result. The encoder is not ported |
| `content/interp_test.go`, `sink_test.go` | `crates/content/tests/interp.rs` (differential: 90 content streams) and `tests/resources.rs` (the tests of tint transforms, images, shadings, patterns, soft masks, the operator limit and the sinks) |
| `raster/golden_test.go`, `page_test.go`, `shading*_test.go`, `image*_test.go`, `jbig2*_test.go`, `inline_image_test.go`, `imagecs_test.go`, `pageres_test.go` | `crates/raster/tests/pages.rs` (differential, end to end, on the same fixtures) and the unit tests of `image.rs`, `shading.rs`, `mesh.rs` |
| `font/family_test.go`, `sfnt_test.go`, `collection_test.go`, `woff1_test.go`, `woff2_test.go`, `woff2glyf_test.go`, `colr_test.go`, `bitmap_test.go`, `bullet_test.go`, `notdef_test.go`, `face_embed_test.go`, `vmetrics_test.go` | `crates/font/tests/faces.rs` (differential, on the same fixtures) and the unit tests of `face.rs`, `woff.rs`, `colr.rs`, `bitmap.rs`, `bullet.rs` |
| `css/*_test.go` | `crates/css/tests/differential.rs` uses each string literal of these tests as input (and those of the layout and HTML tests); the unit tests of each module have the cases that state the rules |
| `html/html_test.go`, `dom_test.go`, `foreign_test.go`, `nesting_test.go`, `ua_test.go` | `crates/html/src/lib.rs` tests (same subjects) and `tests/differential.rs` (1319 committed documents) |
| `filtereffects/parse_test.go`, `layout/borderradius_test.go` | unit tests of `crates/filtereffects` and `crates/layout/src/radii.rs`; `tests/differential.rs` of each (committed recordings: 1960 filter values, 400 geometry cases) |
| `resource/loader_test.go`, data URL tests of `http_test.go` | `crates/resource` unit tests and `tests/differential.rs` (373 committed URLs) |
| `resource/http_test.go` (fetch tests) | `crates/resource/tests/http.rs` against `TestRecordHTTP` (URL pairs, proxy cases, loads against local servers); `crates/omnidoc/tests/open_url.rs` |
| `layout/font/cache_test.go`, `fallback_test.go`, `system_test.go`, `osfont_test.go` | unit tests of `crates/layout-font` (the same subjects, fewer tests: several Go tests are one Rust test) |
| `layout/inline/*_test.go` (14 files) | unit tests of each module of `crates/inline` (the same subjects) and `tests/differential.rs` (256 recorded cases) |
| `layout/css` tests of box generation (`build_test.go`, `anon_test.go`, `counters_test.go`, `tablefix_test.go`, …) | `crates/layout-css/tests/boxtrees.rs`: the box tree of each HTML literal of all the tests of the package (471) and of the showcase |
| `layout/paint` tests | `crates/layout-paint/tests/paint.rs` (the Device calls of 166 pages) and the unit tests of the crate |
| `svg` tests of numbers, transforms, path data and shapes | `crates/svg/tests/geometry.rs`: 2550 recorded cases (committed) |
| `svg` tests of the XML tree and the index (`xml_test.go`, `index_test.go`, `cssnode_test.go`) | `crates/svg/tests/tree.rs`: 906 documents and 544 damaged documents (committed), and the unit tests of `doc.rs` and `index.rs` |
| `svg` tests of the cascade and the style (`cascade_test.go`, `style_test.go`, `hints_test.go`) | `crates/svg/tests/styles.rs`: the style of 11 787 elements of 2333 documents, and the unit tests of `cascade.rs` |
| `svg` tests of the scene (`svg_test.go`, `gradient_test.go`, `pattern_test.go`, `clippath_test.go`, `mask_test.go`, `marker_test.go`, `use_test.go`, `filter*_test.go`, `text_test.go`) | `crates/svg/tests/scene.rs`: the scene of 910 documents, and the unit tests of `scene/mod.rs` |
| `render/vertex_test.go` | `crates/svg/tests/vertices.rs`: 114 path data strings and 11 built paths (417 vertices), 121 bisectors (committed) |
| `svg/draw` tests | `crates/svg-draw/tests/ops.rs`: the Device calls of 893 pages; the unit tests of `clip.rs` |
| `svg/filter` tests | `crates/svg-filter/tests/differential.rs`: 1280 recorded calls of each primitive (committed) |
| `function/function_test.go` (22) | `crates/function/tests/differential.rs`: 278 committed functions (each function of the Go tests, and more), 2974 evaluations with the Go results; and the unit tests of `postscript.rs` |
| `pdf/pdf_test.go`, `contents_test.go`, `malformed_test.go` (tests that parse a generated fixture) | `crates/pdf/src/differential.rs` `core_cases`: 44 committed fixtures, each with the Go dump of the trailer, the pages, the content and each object |
| `pdf/crypt_test.go` | `differential.rs` `decrypt_standard` |
| `pdf/pdf_test.go` concurrency and size-limit tests | `differential.rs` `concurrent_access_gives_the_same_objects`, `decoded_size_limit_is_an_error_class` |
| `pdf/content_scan_test.go` | `content_scan.rs` tests |
| `pdf/fuzz_test.go` | Not ported as a fuzz target. `differential` compares 1831 damaged variants with Go, and `garbage_is_an_error_and_not_a_panic` has the seed inputs |
| lexer and parser cases of `pdf_test.go` | `lexer.rs`, `parser.rs` tests |
| `omnidoc/xlsx_frontend_test.go` | `crates/omnidoc/tests/xlsx.rs` (the same subjects: selection, merges, styles, errors) |
| `xls/xls_test.go`, `golden_test.go`, `fuzz_test.go`; `omnidoc/xls_frontend_test.go` | `crates/xls/tests/reader.rs` (the samples and crafted streams for the same subjects, with seeded mutations); `crates/omnidoc/tests/xlsx.rs` (`xls_frontend`) |
| `internal/epub/fuzz_test.go`, `zipbomb_test.go`; `omnidoc/epub_golden_test.go`, `epub_cover_test.go` | `crates/omnidoc/tests/epub.rs` (the fuzz seeds, the budget with the bomb book, the cover books and the specimen are in the recordings) |
| `internal/pptx/fuzz_test.go`, `pptx_test.go`; `omnidoc/pptx_golden_test.go` | `crates/omnidoc/tests/pptx.rs` (the fuzz seeds, the parser cases and the specimen are in the recordings); `tests/sniff.rs` for `http.DetectContentType` |
| `xlsx/edit_test.go`, `edit_sheet_test.go`, `edit_styles_test.go` | `crates/xlsx/tests/edit.rs` (the fixtures of these tests are in the recording) and the round trip test of `crates/zip/src/writer.rs` |
| `xlsx/*_test.go` (reader tests), `internal/numfmt` tests | `crates/xlsx/tests/reader.rs` (the fixtures of these tests are in the recording) and the unit tests of `dom.rs` (`crates/xml`), `package.rs`, `numfmt.rs` |
| `render/vertex_test.go`, `raster/golden_test.go`, `page_test.go`, `shading*_test.go`, `image*_test.go`, `jbig2*_test.go`, `inline_image_test.go`, `imagecs_test.go` | Not ported: their code is not ported |
| `cmd/omnidoc/cli_test.go`, `convert_test.go`, `rasterize_test.go`, `fontmode_test.go`, `verbose_test.go` | `crates/omnidoc-cli/tests/cli.rs` (the binary against the Go binary, 244 runs) and the unit tests of each module |

## Intended divergences

- Pixels differ from the Go rasterizer (see the contract for the measured baseline).
- Blend modes are `BlendMode`, parsed one time. An unknown name is source-over, as in Go, but the
  parse is at the caller.
- `ShadingDescriber` is `Shader::describe` with a default of `None`.
- A nil `GroupMask` is `None`; a mask is `Arc<AlphaMask>`.
- `image.Image` is an RGBA8 `Pixmap` with an alpha kind. Gray, CMYK and encoded passthrough are not
  modelled yet; `pdfwrite` will need them.
- `Segment` is an enum. `continuation` exists only on `CubeTo` (Go set it only there).
- `Matrix::default()` is the identity (the Go zero value is all zeros). `Matrix.Mul` is `then`.
- `Path.Clone` on nil and `TransformPath(nil)` have no equivalent: a path is not optional.
- `RasterDevice::new` returns `None` above 65535 px on a side (`vello_cpu` limit). Go had no limit.
- The device is deferred. Pixels exist only after `finish()`; Go painted into a caller-owned image.
- `NewRegion` / `WriteBounds` (sub-region render) are not ported (see "Region rendering").
- The Go device log setter is not ported: the Rust crates log through `tracing`. The Go device
  logs no degradation on these paths today.
- `build_clip_mask` unions children with source-over (`a + b − ab`); Go used `max`. They differ
  only where two antialiased edges overlap.
- An image edge is antialiased; Go tested the pixel center.
- Raster: JPEG chroma is interpolated (see the contract).
- Raster: `render_page` after a panic gives the background only (Go gives the page as painted up
  to the fault; the vello backend paints nothing before the end). Cancellation is not ported (see "Cancellation").
- Raster: an image above the pixel limit is an error before allocation, also for a stencil mask.
- Raster: an `/Alternate` chain of an ICCBased space stops at 16 levels (Go has no limit).
- Raster: a JBIG2 stream that is a complete file is read as embedded segments, because
  `hayro-jbig2` sorts the segments of a file by number and a jbig2enc file (end-of-page segment
  number 0) then decodes as a blank page.
- Content: `Interpreter::new` does not take the document (the Go interpreter does not read it),
  and `run` returns nothing (the Go error is always nil).
- Content: the blend mode is parsed when the ExtGState is applied. An unknown name paints as
  `Normal`, and a form group still isolates for it, as in Go.
- Content: `TextGlyph.font_id` is the address of the glyph source as a number, not a string.
- Content: an alpha out of `[0, 1]` saturates when it scales a colour (in Go the conversion to
  8 bits depends on the CPU).
- Content: `transform_outline` does not keep the `continuation` flag (Go makes new segments).
- Function: a result of `pow`, `sin`, `cos`, `atan2` or `log` can differ from Go in the last bits
  (Go has its own implementations). Go on arm64 also fuses a multiply and an add into one
  operation, and Rust does not. The differential test accepts a relative difference of 1e-12.
- Function: a sampled function whose sample count overflows is a parse error. Go multiplies with
  wraparound, parses a table of the wrong size, and panics at each evaluation.
- Function: `Function::parse` takes a document, not an optional one; `Document::empty()` is the
  Go nil document.
- PDF: `Object` is an enum; the compound variants hold an `Arc`. A key that is absent is `None`,
  which is not `Object::Null` (Go: a nil interface and `Null{}`).
- PDF: `Dict` iterates in key order (a Go map is random). `debug()` prints in that order, and a
  real with the Rust float format, not `%g`.
- PDF: `Page` has no pointer to its document. `content_bytes` takes the document.
- PDF: `Document::page` returns `Option`; Go returns an error for a bad index.
- PDF: the decoded-size limit is an argument (`parse_with_limit`), not a package variable.
- PDF: the error is `Error::{Io, Encrypted, NeedsPassword, Filter, Malformed}`. `Filter` holds
  the filter error, so its kind is the class that Go finds with `errors.Is`.
- PDF: with no trailer and two catalog objects, the rebuild takes the catalog with the lowest
  object number. Go ranges over a map, so its choice is random.
- PDF: `ContentScanner` gives an operator as a `String` (lossy for bytes that are not UTF-8).
- PDF: `decoded_stream` loses the image filter name when the decode fails (Go returns the two).
- Filter: `decode` returns `Cow`. A chain with no stage, and a stage with no predictor, gives the
  input back with no copy, as Go returns the same slice.
- Filter: the error is `Error { stage, filter, kind, message }`. `ErrorKind` has one variant for
  each Go sentinel (`Unsupported`, `TooLarge`, `Ccitt`) and `Malformed` for the other errors.
- Filter: predictor parameters that make Go index out of range (negative `Colors`) give a
  `Malformed` error. Go panics, and the page-level `recover` catches it.
- Filter: a PNG predictor with a row longer than the data returns empty output with no
  allocation. Go allocates two rows of `Columns` size first.
- Filter: the CCITT decoder stops with `TooLarge` when its output passes the limit (a row can
  cost one bit of input). Go checks the size only after the stage.
- Filter: `CcittParams.end_of_block` is not read. The Go decoder stores it and does not read it.
- Filter: the LZW table stops at 4096 entries. Go lets it grow; the extra entries cannot be read.

## Quirks kept

- A `restore` on the base clip level removes the clip. In a group it is a no-op.
- A stroke width of 0 or less is 1 px. A miter limit below 1 is 10.
- A `LineTo` or `CubeTo` with no current point starts a subpath as the Go stroker did.
- `clamp8` rounds half up; CMYK conversion is the naive `(1−c)(1−k)`.
- Blend math keeps the Go `math.Min`/`math.Max` NaN result.
- Raster (Go defect kept, fixed 2026-12-06): a font was made again at each `Tf`. Now a font
  object is made one time for each page (see "Slow paths").
- Content: `Tf` reads the size from the last operand; the operand stack
  keeps the last 64 operands.
- Function: an empty array is "missing" (a nil slice in Go), except `/Bounds` of a stitching
  function with one sub-function (an accepted Go defect).
- Function: a short stack is right-aligned in the outputs; `div`, `idiv` and `mod` by zero give
  0.
- Function: a sampled function with many dimensions of size 1 visits 2^m corners, as Go does.
- PDF: numbers go through `f64` in the lexer, so an integer above 2^53 loses precision. A value
  out of the integer range saturates (in Go the result depends on the CPU).
- PDF: a lexer error in the two tokens after an integer, or in the token after `>>`, fails the
  object.
- PDF: cross-reference entries that were read before an error stay, and the rebuild adds to them.
- PDF: only the empty user password is tried. `aes_cbc_decrypt` gives malformed input back as it
  is, less the IV block.
- Filter: a truncated Flate, LZW, ASCII or run-length stream gives the bytes decoded so far.
- Filter: the zlib header test is the Go test (no preset dictionary); data that fails it is read
  as raw deflate.

## Go defects not reproduced (owner decision, 2026-12-01)

The differential runs found five cases where the Go result does not agree with the
specification or the data, and the Rust result does. The owner accepted the Rust result for each;
the contract records them. The Rust behaviour comes from `kurbo` and `miniz_oxide`.

| Cases | Go | Rust |
| --- | --- | --- |
| `svg-painting-stroke-miterlimit-{default,invalid-value,value-with-percent}` | Draws the full miter tip at ratio 4.12 with limit 4 | Bevel |
| `svg-painting-stroke-dashoffset-negative-value` | Starts with a long dash | Starts 15 into the gap |
| Truncated deflate stream (16 of 8372 filter cases) | `compress/flate` drops the last complete symbol (a match or a literal) | Emits the match (258 bytes at most) |
| Stitching function with one sub-function and `/Bounds []` | Reads the empty array as missing; the function does not parse | Parses |
| Type 1 glyph whose charstring uses `div` (22 glyphs of the bundled fonts) | No outline, advance 0 | Drawn |
| Translucent canvas background (`html { background: rgba(…) }`); Rust result accepted by the owner on 2026-12-03 | Writes the straight colour into the premultiplied page image: an invalid pixel such as (0,0,255,128) | Writes the premultiplied colour (0,0,128,128) |

## Raster pages above 1 %

The other 19 pages above 1 %, by cause. Four pairs were compared by eye; the others are assigned
by fixture type and are not all examined.

- Dense text (5 PDF pages) and dense small shapes (4 pattern pages, 3 marker pages): antialiasing.
- Dashes on a circle (6 pages): the dashes drift by about 1 px along the arc. `kurbo` and
  `rasterx` measure the length of a cubic differently.
- `stroke-control-points-clamping-1`: not examined.

The pages above the limit, with their causes, are in `crates/raster-bench/allow-1pct.txt`. CI runs
`raster-bench --limit 1 --allow` on the PDF, DOCX and SVG recordings: a page above the limit that
is not in the file fails, and so does an entry that is no longer above it.

## Font leaf (in progress)

`skrifa` 0.50 (with the `type1` feature) replaces the Go `textlayout` library. It reads SFNT,
Type 1 and standalone CFF.

Ported:

- The glyph program layer (`program.go`) as `Program`, with `glyph_names.rs` (a port of
  `glyphsnames.GlyphToRune`; its table is generated from the Go table, MIT) and `glyf.rs`.
- The PDF font types (`font.go`, `simple.go`, `type0.go`) as `omnidoc_font::new`, with
  `encoding.rs` (tables generated from the Go maps), `tounicode.rs`, `sfnt.rs` (the table code
  of `sfnt.go` and `sfntbuild.go`) and `standard.rs` (the bundled substitutes).
- `content.Glyph` and `content.GlyphSource`, in the new crate `crates/content`.

`Face` (`face.rs`): `load_standard`, `load_script_fallback`, `load_sfnt` (SFNT, collection, WOFF,
WOFF2), the three-step glyph lookup, synthetic bullets, the `.notdef` box, the family name (the
entry selection of the Go library is ported and reads the `name` table directly), colour layers
(COLR version 0 and the supported part of version 1) and colour bitmaps (`sbix`, `CBLC`/`CBDT`).

Go `TestRecordFaces` records 999 font files (27 fixture fonts and 972 damaged WOFF and WOFF2
files), 76 `LoadStandard` lookups and 24 `LoadScriptFallback` lookups; `tests/faces.rs` compares
514 faces and 837 184 values: 0 differences. A decoded WOFF or WOFF2 file has the same bytes as
in Go. Colour layers of each glyph of the COLRv1 fixture and bitmaps of each glyph of the CBDT
fixture (3 sizes) are equal. Of the 972 damaged files the two agree on 965; the container
decoders agree on all of them, and the 7 others are damaged font programs (the accepted
exception; in one, Go panics when a glyph is read). 48 glyphs are under the Type 1 `div` rule.

Differences from Go in `Face`:

- `Face::is_open_type` replaces `OpenTypeFont()`; the shaper leaf will take the font from
  `Face::program().font()`.
- A COLR glyph that refers to itself stops after 64 levels. Go has no limit and overflows its
  stack.
- A PaintColrLayers record at the last byte of the table gives no layers. Go panics.
- `ColorBitmap::img` is straight RGBA at 8 bits; Go keeps the decoded `image.Image`.
- The program bytes of a face are copied two times at load (`Program` and `skrifa`); a
  follow-up for the memory of the embedded target.

The bundled fonts are read from `pkg/internal/font/standard/fonts` with `include_bytes!`; they
move to the Rust tree at cut-over. The Go fonts (Greek and Cyrillic fallback) came from the Go
module `golang.org/x/image`; their files are now in `crates/font/assets/gofont`.

Go records, for 20 fixture fonts, what the Go layer gives; `tests/programs.rs` compares
`Program`. Result: 55 667 glyphs; names, advances, metrics and character maps are equal; 48 295
outlines have the same bits and the others differ by 2e-13 font unit at most (the division by
the em).

Where `skrifa` and the Go library differ, `Program` reproduces Go:

- `glyf` outlines are built from the raw contour points with a port of the Go code
  (`truetype/metrics.go`, `rd_outlines.go`): a contour that starts off the curve starts at its
  first on-curve point; a contour always ends with a segment to its start, also of zero length;
  composite points are `f32` and are not rounded.
- Charstring outlines (CFF, Type 1) come from `skrifa`. A contour ends with a line back to its
  start if it is not there already. A Type 1 `closepath` adds that line and leaves the current
  point of the Go library where it was, so the next `moveto` adds it again.
- A standalone CFF font has no character map, advance 0 and no metrics.
- SFNT metrics: the OS/2 typographic values if the font sets USE_TYPO_METRICS, else `hhea`
  (also with no OS/2 table: rule `sfnt-no-os2-metrics`).

PDF fonts: Go makes the glyph source of each font in the page resources of 48 fixture PDFs (54
fonts; 3 give an error class) and decodes four byte strings; `tests/pdf_fonts.rs` compares
55 918 glyphs: code, width, character, the space flag and the outline. 0 differences.

Accepted Go defect (2026-12-01): the Go Type 1 charstring parser has no `div` operator, so it cannot
load a glyph that uses it: 22 glyphs of the 8 bundled Type 1 fonts (`hyphen.alt`,
`hyphendbl.alt`, `tie`, `undertie`, `undertieinverted`) have no outline and advance 0 in Go.
`Program` draws them. One visible effect was that in a bundled font with no `/Encoding`, code 0
went through the Type 1 character map entry for U+0000, which was the last glyph with no
character (`hyphendbl.alt`); since rule `type1-cmap-standard-names` U+0000 is not mapped, and
code 0 shows nothing, as in Go. The tests counted the class (22 glyphs in `programs`, code 0 of
17 fonts in `pdf_fonts`).

Accepted difference (2026-12-01): damaged font programs. `skrifa` and the Go library are different
parsers and do not accept the same damaged fonts. `tests/damaged_programs.rs` measures 900
damaged variants of 6 fonts: the two agree on 745 (619 parse, 126 do not); only Go parses 52
(48 of them Type 1), only Rust parses 103. Rust does not panic on any.

Not covered by the recording: a symbol character map (the PDF simple-font path looks up
U+F000 + code), a font collection, and a font with bitmap or SVG glyphs and outlines (the Go
library tries the bitmap tables first).

## CSS leaf

`crates/css` is the Go CSS engine: tokenizer, stylesheet and declaration parser, selectors, the
cascade with presentational hints and custom properties, and the typed values (colours with
`color-mix()`, gradients, grid tracks and areas, backgrounds, box shadows, radii, transforms,
counters, `@font-face`, `@page`).

Go `pkg/internal/html/portcss_test.go` (`TestRecordCSS`) records, by reflection (so private
fields are in the dump): 283 stylesheets with their `@page` resolution; 4604 string literals as
declaration lists and as colours; each literal as the value of each of 190 properties (85 171
values that change the style), three ways (direct, through a custom property, and as the
fallback of an `!important` declaration); the cascade on 525 documents (the showcase and each
literal that is HTML; 8572 element styles, for screen and for print) with the count of log
messages; 280 counter formats; 34 gradients and 71 track lists with their geometry.
`tests/differential.rs` compares 276 020 values: **0 differences**. A float can differ by 1e-12
relative. The test was checked with a deliberate defect (it reported it). The recording is
770 MB.

Design differences from Go:

- A keyword of `ComputedStyle` is `Text`: a static string or shared text, so a style copy for
  each element does not allocate. Go copies string headers.
- Go `int` is `i64`. On the 32-bit target Go `int` is 32 bits; the Rust port is the same on each
  platform.
- `Node::sibling_index` is a method with a default (`None`); Go has the optional interface
  `SiblingIndexer`.
- The logger gets one message (`Fn(&str)`); the quoting of a selector in a message is that of
  Rust `{:?}`.
- `UsedPage::margin_boxes` is in slot order. Go gives map order.
- `compute_margin_box` is a function; in Go it is a method of `Stylesheet` that does not use the
  sheet.
- Validity of a declaration with `var()`: Go applies it to a probe style (each field changed by
  reflection) and calls it valid if the probe changes. Rust has no probe: `apply_declaration`
  returns whether the property accepts the value, and leaves the style as it was if not (see
  `css-no-probe`).
- Limits where Go has none (its stack grows): `color-mix()` nested above 64 levels is not a
  colour; an `@media` block nested above 64 levels is ignored.
- Input is `&str`. Go accepts bytes that are not UTF-8; the caller of the Rust crate converts.

Quirks kept (each is Go behaviour that the recording has; candidates for follow-ups):

- A pseudo-element selector (`::before`) is dropped here; the layout has its own path.

For the HTML speed goal: `Resolver::compute` tests each rule of each sheet against each element,
and parses the `style` attribute and each matched value again for each element. A rule index by
tag, id and class, and parsed declarations kept with the rule, are the first candidates. They
do not change the output.

## HTML leaf

`crates/html` parses HTML with `html5ever` and gives the DOM that the cascade and box generation
read. Go `TestRecordHTML` records the DOM of 1319 documents (the showcase, each string literal of
the Go tests that has a tag, and documents with nesting near the limit): each element with its
attributes, sibling positions and inline `<svg>` markup, each text node, the `<style>` sheets and
the `<link>` references. `tests/differential.rs` compares them: **0 differences** (3 documents
are under the byte order mark rule). The recording (1.7 MB) is committed, so the test needs no Go.
The markup of an inline `<svg>` has the same bytes as in Go.

Design differences from Go:

- One arena of nodes; an element is a handle (`ElementRef`, two words, `Copy`). Go has a tree of
  pointers.
- `css::Node` is generic (`trait Node<'a>: Copy`), so that selector matching has no dynamic call
  and a handle can be the node. In Go it is an interface.
- The sibling positions of an element are computed one time at parse. Go counts the siblings at
  each call (quadratic for a parent with many children). The values are equal.
- The nesting count is made on the tokens that go to the tree builder, in one pass. Go makes a
  separate tokenizer pass before the parse. In foreign content the two tokenizers do not treat
  the same elements as raw text, so the count can differ there.
- `ParseError::TooManyOpenElements` is the Go parser error at 512 open elements (`<span/>` 511
  times). In Go it is an error with no type.
- Attributes are in key order. Go has a map.

Accepted Go defect (owner delegation, 2026-12-01): a byte order mark at the start of a document
is text in Go (a text node under `<html>`). Rust drops it, as the HTML standard says.

Not the same as Go: bytes that are not UTF-8 become U+FFFD (Go keeps the bytes).

Measured on the showcase (1902 elements, M-series, best of 30): parse 1.63 ms (Go 1.73 ms);
cascade 1.72 ms (Go 2.29 ms). These two steps are about 0.1 % of the frame time that the
dashboard project gives (layout 0.57 s and raster 3.9 s on the board), so they are not where
the speed work is.

## Layout core and filter grammar

`crates/filtereffects` is the CSS `filter` function list grammar; `crates/layout` has the pages
and items that a layout engine gives to the painter, the corner radii and the rounded rectangle.
Recordings (committed): 1960 filter values and 400 generated geometry cases; 0 differences, and
the corrected radii have equal bits.

Design differences from Go:

- `layout::Item` is an enum. The Go `Item` is a struct with a kind and each payload, 784 bytes
  for each item; the Rust `Item` is 112 bytes. A page has thousands of items, so this is less
  memory to write and to read on the embedded target, with no change of output.
- `GlyphItem::runes` is `Runes`: one character needs no allocation. Go has a slice for each
  glyph.
- `GlyphItem::outline` and `face` are `Arc`; images are `Arc<Pixmap>` (Go `image.Image`).
- `filtereffects::Function` is an enum; the length resolver is `&dyn Fn(&str) -> Option<f64>`.
- `append_rounded_rect` takes the point transform as a closure, as Go does.

## Resource loader and face cache

`crates/resource`: the loader trait, `MapLoader`, `DirLoader`, and `data:` URLs. Go
`TestRecordDataURLs` records `LoadDataURL` on 373 URLs; 0 differences. Go parses a data URL with
`net/url` first, so the data stops at the first `?` or `#` and a control character makes the
URL invalid; the port keeps that (a follow-up: an SVG data URL with a `#` colour that is not
escaped is cut).

`crates/layout-font`: `FaceCache` (`@font-face` rules, a provider, bundled substitutes, the
fallback for one character), `DiskFontProvider`, `OsFontProvider`. There is no recording: the
Go tests of the package are ported as unit tests with the same fixture fonts.

Differences from Go:

- `ResourceLoader::load` has no context (see "Cancellation").
- `DirLoader` cleans paths with `/` only (Unix). Go uses the separator of the platform.
- A directory is read in name order (Go `os.ReadDir` gives that order).
- `OsFontProvider` uses `fontdb`: the family name must be equal (no case), and the weight and
  style select the face. Go `sysfont` matches by similarity and can give another family, which
  the family check then rejects. So the two can find different files for a name that is not
  installed exactly. The first lookup reads the system font list (1.2 s on this machine); the
  embedded target has no need for it.
- A face is `Arc<Face>`; a miss is kept in the cache as in Go.

## Inline text layout

`crates/inline`: text runs to glyphs (`shape`), glyphs to lines (`break_lines`, `break_next`),
the visual order of a line (`reorder`), grapheme cluster starts, truncation with an ellipsis, and
glyph rotation in vertical text.

Go `TestRecordInline` shapes 32 texts (Latin, accents, tabs and newlines, Hebrew, Arabic with
marks and ligatures, mixed directions, directional controls, emoji, CJK, control characters) in
4 families and 2 run layouts (one run; an inline box with two runs, an atomic box and a forced
break), and records the glyphs, the lines, the visual order for each direction, the cluster
starts, the rotations and the truncation. `tests/differential.rs`: 256 cases, 9536 glyphs,
13 998 checks, **0 differences**. The Arabic glyphs, advances and offsets from `harfrust` are
equal to those of the Go HarfBuzz port on these texts. 6 cases are under the Type 1 `div` rule
(U+0000 in a Type 1 face).

Measured (this machine, best of 20, shape and break of one paragraph of 85 characters): Go
176.6 us, Rust 14.6 us. Arabic (17 characters): Go 71.7 us, Rust 13.1 us. The output is equal.
The reason is the next point.

Design differences from Go:

- `Face` keeps the outline of each glyph after its first use (`outline_shared`), and a glyph has
  an `Arc` of it. Go decodes the outline again for each character of the text.
- A glyph has `Runes` (no allocation for one character), `Arc` for its face, inline box and
  atomic item. `AtomicItem::reference` is a number; in Go it is `any`.
- `truncate_with_ellipsis` gives `None` if the line fits; Go gives the line and `false`.
- `shape` has no context parameter (see "Cancellation").
- The grapheme, pictograph, mirror and vertical script tables are written from the Go tables,
  so the two have the same Unicode data.

Quirks kept:

- The header strips of a collapsed table that repeat on a later page are found by their
  position in the header band; a strip of height 0 at the band edge repeats too.
- After a paragraph separator in a line (a carriage return that a face has a glyph for), the
  rest of the line has the level of the character before it.
- Text is shaped one character at a time, with no kerning and no ligatures, but for the scripts
  of `needs_complex_shaping`.
- A line breaks at spaces only (and between clusters where `word-break` permits); there is no
  UAX #14 line breaking.

## Box generation

`crates/layout-css` has the box tree (`BoxNode`) and `build`: the cascade for each element,
display classification, floats and positioning, replaced elements and form controls, text
boxes, then counters and list markers, anonymous boxes and whitespace, table parts, and flex
and grid items.

Go `TestRecordBoxTrees` records the box tree of 472 documents (the showcase with its linked
stylesheets, and each HTML literal of the tests of the Go package), for the screen and for
print: each box with its kinds, spans, text, marker, replaced content and style, the running
boxes, the font faces, the page rules and the count of log messages. `tests/boxtrees.rs`:
11 952 boxes, **0 differences**. Styles are compared with the float tolerance (the `cos` of a
`rotate()` differs in its last bit between `libm` and Go).

Design differences from Go:

- A box has `Arc<ComputedStyle>`. The text children of one element share one style. Go copies
  the style struct into each box.
- `build` gives the author stylesheets in its result (`BoxTree::author_sheets`). Go writes them
  into the document.
- `ReplacedContent::host_parent` is the index of the element (`Document::element_at`). In Go it
  is the node.
- The several `Build…` functions of Go are one `build` with a media parameter.
- There is no panic recovery around box generation.
- `css::Transform::default()` is the identity (the Go zero value is all zeros), so an
  anonymous box, which has the default style, has no transform (rule `anon-fragment-identity`).

## CSS layout engine (in progress)

`Engine::layout` lays out a box tree as one page: block, inline, flex, grid and table formatting contexts, margin
collapse, floats, relative, absolute and fixed positioning with stacking contexts, replaced
elements, form controls, background images and gradients, box shadows, filters and transforms.
`Frags::append_items` gives the items in paint order.

Go `TestRecordLayouts` records the layout at 800 points of the 472 documents of the box tree
test and of generated documents: 72 flex (direction, wrap, justify, alignment, gaps, sizes), 40
table (border model, layout algorithm, width, direction, spans, caption, groups, alignment) and
64 grid (track lists, auto flow, placement, spans, named areas, alignment, gaps). The recording
has the geometry of each fragment and the items of the page. `tests/layouts.rs` compares each
fragment (rectangle and list lengths) and each item (kind and numbers), with tolerance 1e-6,
the page size, the canvas background and the count of log messages: **633 documents, 4338
fragments, 25 636 items, 0 differences**. Not compared: the 15 documents with SVG content, which
is not ported yet.

The generated grid documents found one difference that the literals of the Go tests did not
reach (the implicit track sizes, since fixed: rule `grid-auto-tracks-cycle`).

Pagination: `Engine::layout_paged` (pages of one size) and `Engine::layout_paged_doc` (`@page`
rules: sizes, margins, named pages, margin boxes with counters, named strings and running
elements, marks and bleed). Blocks go to pages; a block that does not fit is split (lines with
widows and orphans, block children, table rows with the header rows again, flex and grid
bands); forced and avoided breaks; floats and positioned fragments go to the page of their
position.

Go `TestRecordPagedLayouts` records the pages of 520 documents (the 472 of the box tree test
and 48 generated documents for pagination) in two modes: `LayoutPaged` at 800 by 260 points,
and `LayoutPagedDoc` with the `@page` rules and print media. `tests/layouts.rs`
(`paged_layouts`) compares the page count, each page size and each item: **1010 layouts, 3581
pages, 1 197 583 items, 0 differences**. Named rule, 1372 pages: Go puts the margin boxes of a
page in the order of a map iteration, so on a page where the item sequence differs the items
must be equal as a set. Not compared: the 30 layouts with SVG content.

The test was checked with changed constants (the default line height, the default widows, the
gap of the crop marks): each gives differences.

Design differences from Go:

- The fragments are in an arena (`Frags`), and a fragment names another by its index. Go has
  pointers; the layout moves a fragment after it is in several lists.
- `Fragment::bg_images` only: Go has `BgImage` too, which is the last layer.
- `propagate_canvas_background` is a function for the caller (it changes the style of a box);
  in Go it is in `Layout`.
- No cancellation (see "Cancellation") and no panic recovery in `layout`.
- A copy of a fragment (a part of a split block, the root and body of a page) shares its
  children by index, as the shallow copies of Go do. Its background layers are its own, and its
  glyph lists are shared by `Rc` until a move copies them (Go shared both by pointer). So
  `Engine` and `Frags` are not `Send`; the pages that they give are.
- The margin boxes of a page are in slot order (`BTreeMap`). In Go the order is that of a map
  iteration.
- The caller takes the canvas background (`propagate_canvas_background`) before a paged layout
  too.
- A flex container gives an item a definite height for one layout through
  `Engine::with_definite_height` (a map by box). Go changes the style of the box and puts it
  back.
- `text-transform`: `char::to_uppercase` where the result is one character. Go `strings.ToUpper`
  uses the simple case mapping, which differs for a few characters. `capitalize` uses
  `char::is_alphabetic`; Go uses `unicode.IsLetter`.
- GIF, WebP and HEIF images do not decode yet (logged).
- An SVG reference is found by its text (`.svg`, `data:image/svg`); Go reads the content.

The Go quirks that the port first kept here are fixed (see "Fixed after the port").

## SVG filter primitives

`crates/svg-filter`: the float pixel buffer, the colour spaces, Gaussian blur (three box blurs
for each axis), colour matrix, flood, offset, crop, composite, merge and blend. The CSS
`filter` property and `box-shadow` use them too, so they are ported before the SVG documents.

Go `TestRecordFilterCases` records 1280 calls on generated buffers (transparent, opaque and
partly transparent pixels; regions inside, outside and across the buffer; values out of range
for the primitives that clamp). `tests/differential.rs`: **1280 cases, 0 differences**; the 5640
8-bit channels of `to_rgba` are equal. The tolerance is 1e-5 for a float channel: on arm64 Go
fuses a multiply and an add, so a `f32` colour matrix row differs in its last bits by platform.
The blur has adds and one multiply only, and is bit-equal.

One recorded case showed that fusion decides a result: a blend of a gray colour below 0 is 0/0
with plain arithmetic and a number with fused arithmetic. No primitive gives a blend such
values, so the recorder does not.

Design differences from Go: an input is a `&Buffer`, not a pointer that can be nil (the caller
gives an empty buffer); `crop` gives a copy where Go gives the input itself; `blend` takes a
`BlendMode`, and `blend_mode_from_css` maps the CSS names.

## SVG geometry (first part of the SVG port)

`crates/svg` has the functions with no document: numbers, lengths, angles, `transform` lists,
the viewBox matrix, path data with elliptical arcs, and the outlines of the basic shapes.

Go `TestRecordGeometry` records 2550 cases: the attribute values of the 867 resvg test files
(117 path data strings, 2051 shape elements, transforms, viewBoxes, lengths) and edge cases.
`tests/geometry.rs`: **2550 cases, 0 differences**, with one named rule (4 cases).

- Tolerance of path coordinates: 1e-6. The centre of an arc whose radii are too small is the
  square root of a rounding residue, so the last bits decide 1e-8 of the result.
- Rule "arc split": an arc of a quarter turn within rounding is one cubic or two, by the last
  bit of its sweep. Go on arm64 fuses a multiply and an add, so Go on arm64 and Go on amd64 do
  not agree on it; the port agrees with plain IEEE arithmetic (checked with a third
  calculation). The two paths have the same vertices; the extra segment is a continuation, so
  markers do not move.

## SVG document tree

`crates/svg/src/doc.rs` (Go `xml.go`, `cssnode.go`) and `index.rs` (Go `index.go`): the element
tree, the selector view of an element, the id tables and the author stylesheets.

- The XML reader is `quick-xml` (owner decision, 2026-12-01: "use a rust xml, its fine if
  malformed input is rejected"). `roxmltree` was tried first: its parser recurses for each
  nested element, and a document with 3000 nested elements overflowed the stack.
- The structure of the Go reader stays, because a stream reader gives it at no cost: an error
  before the root is an error; an error after the root gives the elements that were read, with
  a log message; the tree is cut at depth 1024; a reference that is not known stays as written.
- The elements are in one `Vec` in document order; a parent, a child and an id table entry are
  indices (`ElId`). Go has pointers.
- Not ported yet: `cssNode.hostParent` (the parent chain into the host HTML document). It comes
  with the HTML integration.

Go `TestRecordTrees` records the tree and the index of each document. `tests/tree.rs`:

- Documents that are XML (the 867 resvg files and 39 edge cases): **906 documents, 9751
  elements, 0 differences**. The dump has each element, attribute, class, text run, id table
  entry, stylesheet (rule and declaration counts) and warning key, and the log count.
- Damaged documents (22 written cases; cuts and byte changes of each tenth resvg file): 544.
  532 have the result class of Go, 474 have the tree of Go, 0 are read by Go and rejected by
  Rust. In 12, Go gives an error and Rust gives a tree or the "not SVG" class. No panic.

Differences from Go on input that is not XML (not in the differential rule above):

- The two tokenizers stop at different places, so the elements that stay can differ.
- The HTML entity names are the HTML 5 set; Go has the HTML 4 set.
- A document with an `encoding` declaration that is not UTF-8 is read as UTF-8. Go rejects it.
- The text after the end of the root element is not read. In Go, a second root element
  replaces the first.

## SVG cascade and style

`crates/svg/src/cascade.rs` (Go `cascade.go`, `hints.go`, `cssnode.go`) and `style.rs` (Go
`style.go`, `color.go`).

- `HostContext.Parent` is a Go `css.Node` of the host HTML tree. Here the host gives the
  ancestors of the `<svg>` element as a list (`HostElement`: tag, id, classes, attributes,
  sibling position), so the SVG crate does not depend on the type of the host tree. The
  selector view `CssNode` is an enum: an SVG element or a host ancestor.
- The Go fields with a closed set of strings (`maskType`, `overflow`, `textAnchor`,
  `direction`, `unicodeBidi`, `writingMode`, `textOrientation`, the baselines, the decoration
  lines) are enums with `as_str`.
- `dashes` is `Arc<[f64]>` and a decoration has an `Arc<Style>`: a style is copied for each
  element, as in Go, and the copies share these.
- Go `Style.apply(nil, ctx)` is `Style::inherit`.

Go `TestRecordStyles` records the style of each element, the style of each decoration line, and
the style after `rebaseDecorations` and `resetBaselines`. The documents: the 867 resvg files;
1442 generated documents (each property with each form of value, as a presentation attribute
and in a `style` attribute, on a parent and a child); 16 documents for the cascade; 8 inline
documents with the sheets and the ancestors of a host. `tests/styles.rs`: **2333 documents,
11 787 elements, 0 differences**; the log counts agree. Floats are compared by their bits, with
the 1e-12 tolerance as the fallback (not used in this run).

Mutation check: 34 changes to `cascade.rs` and `style.rs`; 31 are detected, 1 does not
compile, and 2 are equivalent (the `inline` key of the important sort, because an inline
declaration has the highest specificity; the `trim` before the `%` test of an opacity).

## Path vertices

`crates/render/src/vertex.rs` (Go `render/vertex.go`): the vertices of a path with the
direction of the path at each, for SVG markers. `render` now depends on `libm` (`atan2`,
`hypot`).

Go `TestRecordVertices` (in `pkg/internal/svg`, which has the path data parser) records the
vertices of the 86 path data strings of the resvg files, of 28 edge cases, and of 11 paths
that are built from segments (a segment with no `MoveTo`; a run of arc cubics with no last
cubic), and 121 bisectors. `crates/svg/tests/vertices.rs`: **417 vertices and 121 bisectors,
0 differences**. A tangent is compared by its direction: with the "arc split" rule its length
can differ. Mutation check: 13 changes, all detected.

## SVG scene

`crates/svg/src/scene` (Go `svg.go` and the 13 files of the scene builder): the scene of a
document. `Scene::parse` and `Scene::parse_with_host` are Go `Parse` and `ParseWithHost`.

- A clip path, a mask, a marker and a filter are built one time for each id and shared
  (`Arc`), as the Go pointers. `render::Shader` is now `Send + Sync`, so a scene is `Send`.
- The Go node interface is the enum `Node`. The units strings are the enum `Units`.
- `FilterInput` is an enum. Its default is `Result(0)`: the zero value of the Go struct, which
  an input that a primitive does not read has.
- Go `resolveFilterRef` gives `(filter, ok)`; here `Option<Option<Arc<Filter>>>`: `None` is "the
  element is not drawn".
- The style of a text character is an `Arc<Style>` that the characters of a run share. Go
  copies the struct for each character.
- A gradient is a `raster::Shading`, as in Go (`raster.NewAxialShader`, `NewRadialShader`).

Go `TestRecordScenes` records the scene of each document as text: each group, shape, text
character, style, path, clip path, mask, marker, pattern tile and filter primitive; a gradient
is its matrix and its colour at 36 points. The documents: the 867 resvg files; 33 generated
documents for the paths that the resvg files do not reach (the size of the root, each kind of
node, `href` chains and cycles, each limit); 8 inline documents with a host; 2 that are not
SVG. `tests/scene.rs`: **910 documents, 12 814 lines, 0 differences**; the log counts agree.

- Tolerance: 1e-6 for a float (path coordinates, as in "SVG geometry"; the values of a colour
  matrix are `f32`), 1 for a channel of a gradient sample.
- Rule "arc split" (see "SVG geometry"): 5 lines, the rounded corners of size 0.1 in bounding
  box units.
- The scene test found a difference in the ported shape code: a `circle` with a percentage
  radius, and an `ellipse` with one radius, logged the percentage warning two times. Fixed
  (`shapes.rs` reads each attribute one time, as Go).

Mutation check: 82 changes to the scene code; 79 are detected (one by a stack overflow: the
pattern cycle guard), 3 are equivalent (`fragment_id` of `#`; a `use` in a clip path that names
a `use`; the case of `currentcolor` in `drop-shadow()`).

## SVG draw

`crates/svg-draw` (Go `svg/draw`): `Renderer` draws a `Scene` on a `Device` and is a
`layout::VectorScene`: groups, shapes, gradients, patterns, clip masks, masks, markers, the
transform device, filters (the element on an offscreen surface, the primitives of `svg-filter`,
the result as an image), and text (shaping with `inline::shape`, positions, spacing,
`textLength`, vertical mode, bidirectional order, anchors, decorations).

- Go copies a group, a shape or a text to draw it with no filter, opacity, clip and mask. Here
  the functions that draw the content have these as parameters; no node is copied. For a
  filtered text the opacity of the element is the parameter `hoisted`.
- The flags and the counts of one draw (`warnFlags`) are `Cell` fields, so the closures that
  draw a filter source can share them.
- Go `boundsFunc` is `Option<&dyn Fn() -> Option<Rect>>`. The box of a group is computed again
  at each call, and a text is shaped again at each layout, as in Go.
- A placed glyph has a reference to its `TextChar` (style, paints, clip path, mask); Go copies
  these into each glyph.
- A mask that the draw combines from two clip masks is not a mask of the device. The Go
  recorder writes its pixels (`DefineMask`); `odr::Recorder` now does the same, and
  `compare_with` compares only the id of a mask with no pixels (a recorder has no rasterizer).

`tests/ops.rs` draws each document through `layout-paint::paint_page`, as the Go SVG frontend
does, and compares the Device calls with the Go recording (`TestRecordDeviceOps`): the 867
resvg files, and 26 generated documents (Go `svgDrawDocs`, recorded as `svgx-`) for the paths
that the resvg files do not reach. **893 pages (230 with text), 208 844 calls, 0 differences**.

- An image from a filter is rasterized by the Rust backend: mean difference 1.0 at most.
- Rule "arc split": 4 pages. Rule "combined clip mask" (the pixels are not compared): 14 pages.
- The log counts are not compared: the Go recorder has no log count.

Mutation check: 121 changes. 115 are detected. 6 are equivalent: the stroke scale of the
transform device (the matrix from the device to a filter has the determinant 1); in the text
code, the direction in the shaping run key, the second search for the character of a glyph,
the `pre` white space of a run (the scene has collapsed the white space), the gap after the
last glyph of a `textLength` range (the next line sets it to 0), and the size test of a clip
outline (a shaped glyph has a size).

Trap: `TestRecordDeviceOps` writes `manifest.tsv` for the inputs of that run. A run with
`OMNIDOC_RECORD_ONLY=svgx-` leaves a manifest with only those, and `raster/tests/pages.rs` then
finds no PDF page. Record all the inputs (54 s).

## SVG in HTML layout

`crates/layout-css/src/svg.rs` (Go `layout/css/svg.go`) and the SVG paths of `replaced.rs` and
`background.rs`: an inline `<svg>`, an `<img>` of an SVG document, and an SVG background.

- `ReplacedContent.host_ancestors` has the ancestors of an inline `<svg>` (tag, id, classes,
  attributes, sibling position); the box builder fills it. Go keeps a `css.Node` of the parent.
- `Engine::set_author_sheets` is Go `SetAuthorSheets`: the page CSS reaches the SVG content.
- The key of the inline cache is the markup and the host values (parent index, colour, font
  size, family). Go uses pointers in the key.
- `svg_draw::Renderer` has an `Arc<Scene>`: one parsed document can be in more than one
  fragment.
- Go recovers from a panic of the SVG parser. The Rust parser has no panic path that is known;
  there is no `catch_unwind`.
- `Engine::unported` now has only "image format" (GIF, WebP, HEIF). The showcase document uses
  these, so it is still not compared in the layout tests.

The documents with SVG are now compared: layout 647 of 648 documents (was 633), paged layouts
1038 of 1040, paint 169 documents with 175 pages and 3024 Device calls (5 new documents of Go
`svgPaintDocs`: host CSS and inherited values, each form of intrinsic size, scaled and broken
images, SVG backgrounds). 0 differences. Mutation check of the wiring: 18 changes; 15 detected,
3 equivalent (the empty markup case; a scene size of 0, which `resolve_size` never gives; the
intrinsic size of a background, which is the scene size when the attributes give none).

## GIF and WebP images

`crates/layout-css/src/images.rs`: GIF with the `gif` crate (the first frame, in the rectangle
of the frame, as Go `gif.Decode`), WebP with `image-webp`. Go returns a lossy WebP image as
`YCbCr`; the port takes the Y, U and V planes from `image_webp::vp8::Vp8Decoder` and converts
them with the formula of Go `color.YCbCr.RGBA` and the nearest chroma sample, so the pixels are
the Go pixels (no JPEG-type tolerance). The format sniff uses the magic strings of the Go
decoders. HEIF: see "HEIF images and the HEVC decoder".

Go `TestRecordImages` records `decodeImageBytes` on the GIF and WebP fixtures, generated images
(palettes, a transparent entry with a colour, frames not at the origin, lossless WebP), PNG and
JPEG with no content type, and damaged variants; and Go `color.YCbCr.RGBA` on a grid of 5070
values (`tests/data/ycbcr-cases.bin`, a unit test). `tests/images.rs`: **28 inputs, 0
differences**; 78 damaged inputs: 75 with the result and the pixels of Go, no panic. Mutation
check: 9 changes, 8 detected, 1 equivalent (the version byte of the GIF sniff: the `gif` crate
rejects the file).

### Error text of an image that cannot be decoded (2026-12-05)

The decode error is in the log (`-v`: `css layout: decode image ... failed: <text>`). The text
was the text of the Rust decoders. `crates/layout-css/src/decode_errors.rs` now does the Go
checks before the compressed data, with the Go text: the PNG signature, the JPEG SOI marker,
the GIF header, version and global colour table, and the RIFF container and the chunk order of
WebP (Go `x/image/riff` and `x/image/webp` `decode`). A cut JPEG or WebP image chunk gives
"unexpected EOF". An empty PNG gave "EOF"; Go `png.Decode` gives "unexpected EOF" (fixed).

Decode differences that the new cases found and that are fixed:

- A JPEG file with no EOI marker after its last scan: Go fails ("unexpected EOF"); `zune-jpeg`
  decoded it. `jpeg_has_end` checks for the marker.
- A WebP file with other chunks before its image chunk (no `VP8X`): Go decodes it;
  `image-webp` failed. A lossless image in a `VP8X` file without the alpha flag, or with the
  `alpha_is_used` bit of its header clear: Go keeps the alpha of the data; `image-webp` gave
  alpha 255. Rust now decodes a file of the image chunk only (`simple_webp`), with the alpha bit
  set for a lossless chunk.

`TestRecordImages` also records the error text, with 18 inputs for the decoders (no data, one
byte, text), 25 RIFF and chunk-order cases, 5 cut JPEG files, and damaged variants of the PNG
and JPEG fixtures. `tests/images.rs`: **83 inputs, 0 differences; 332 errors of both, 0 with
other text** (rules: `decoder-detail` 69, `webp-animated-sniff` 1); 294 damaged inputs, 290 with
the result and the pixels of Go.

- `decoder-detail`: a damaged or cut file that fails inside its compressed data has the text of
  the Rust decoder; the Go decoders are not ported. The test accepts it only when the Rust text
  is not a text of the container checks (which are the Go checks), and not for a cut file for
  which Go gives "unexpected EOF". Go decodes the data of an `ALPH` chunk at that chunk, before
  it checks the chunks after it; Rust decodes it with the image, so a damaged WebP file with an
  `ALPH` chunk can fail a later chunk check in Rust and the alpha data in Go.
- `webp-animated-sniff`: Go `image.Decode` (no content type) gives "webp: invalid format" for an
  animated WebP; Rust gives the text of the WebP content type, "webp: animated images are not
  supported".

Mutations: 30, 29 detected, 1 equivalent (an EOF error of the WebP decoder, which the flag of a
cut image chunk already covers; the branch was removed).

`rust/scripts/record.sh` records all the Go results in one directory (CI uses it). CI recorded
the Device calls in the top directory, but the tests and `raster-bench` read `<dir>/odr`; fixed.

## HEIF images and the HEVC decoder

`crates/hevc` (Go `pkg/internal/hevc`, 21 files) decodes one intra HEVC picture: CABAC,
parameter sets, slice headers, the coding quadtree, intra prediction, residual coding, scaling
lists, transform skip, PCM, tiles, WPP, deblocking and SAO. `crates/heif` (Go `pkg/heif`) reads
the container (items, locations, references, properties, grids, the alpha plane), converts the
colours, and applies the clean aperture and the orientation. The layout decodes `image/heic` and
`image/heif` with it; a 16-bit image becomes 8 bits as the Go Device recorder reads a Go
`NRGBA64`.

- Go decodes WPP rows, tiles and grid tiles on more than one goroutine; the port decodes them in
  order. The pixels are the same (the parallel path of Go gives the result of its serial path).
  Follow-up: a parallel decode in Rust, for the speed of large photographs.
- Go parses a slice header first with a PPS in the order of a map iteration (random), so a file
  with more than one PPS can give a different error from one run to the next. The port takes
  the PPS with the lowest id first.
- Go iterates its item and association maps in random order (the alpha item of an image with
  two, the item limit). The port uses id order.
- Go recovers a panic of the decoder as `ErrInvalid`; the port does the same with
  `catch_unwind` (no damaged file in the recording reaches it).
- The Go `Frame` slices its planes at the conformance window; the Rust `Frame` keeps the planes
  and has the offsets (`y_offset`, `c_offset`).

Go `TestRecordHEIF` (`pkg/heif/portheif_test.go`) records `Decode` on the 45 committed HEVC
payloads (each as a HEIF file), the three HEIF fixtures, 57 files built with the Go test builder
(each orientation and mirror, clean apertures, colour descriptions, grids, alpha planes,
multi-extent and idat items, unsupported and invalid files) and 296 damaged variants. The result
class (heif or hevc, invalid or unsupported) and every byte of the image are compared.
`crates/heif/tests/heif.rs`: **105 files (85 images) and 296 damaged files, 0 differences**.
The image recorder of the layout (`TestRecordImages`) has the HEIC fixtures and a 10-bit image
with a 10-bit alpha plane: 0 differences.

Two payloads were added to `testdata/gen/heif/payloads` for paths that no fixture reached: QP
49 with chroma QP offsets (the chroma QP table above 43) and adaptive QP in 16x16 quantization
groups. They were made with the x265 command (`generate.sh` has the note).

Mutation check: 34 changes; 28 detected, 1 anchor not found, 5 not detected: 2 equivalent (the
`greater1Ctx` increment above 3; the clean aperture limit of `configDims`, which only changes a
size check), and 3 paths that no input reaches: PCM bit depths, QP prediction from the CTB on
the left, `pcm_bit_depth` above the sample depth.

With HEIF, each image format of the showcase decodes, so the showcase document is compared in
the layout tests too: **layouts 648 of 648 documents, paged layouts 1040 of 1040, 0
differences**. `Engine::unported` is removed: nothing is left that it can name.

## Compound files (CFB)

`crates/cfb` (Go `pkg/internal/cfb`) reads OLE2 containers: the header, the DIFAT, the FAT, the
directory tree, the mini stream. A name is found with the simple case folding of
`omnidoc_xml::case::equal_fold`.

Go `TestRecordCFB` (`pkg/internal/cfb/portcfb_test.go`) records a text transcript (each `List`
entry, each `ReadStream` result with an FNV-1a hash, and `Has`/`HasStream`/`ReadStream` probes)
of the two XLS samples, built files (v3, v4, a DIFAT chain, case and Unicode names, the mini
stream cutoff, a balanced directory tree, a short last sector, a directory cycle), 30
corruptions and 24 damaged variants of each small input. `crates/cfb/tests/cfb.rs`: **955
inputs (407 opened), 0 differences**.

Mutation check: 14 changes, 13 detected. Not detected: the limit of the DIFAT walk, which is
equivalent (the cycle check stops the walk first).


## ZIP archives

`crates/zip` is a port of the reading part of Go `archive/zip` that omnidoc uses: `NewReader`,
the file list, and `File.Open` read to the end with a limit (`io.ReadAll(io.LimitReader(rc,
n))`, the pattern of each OOXML and EPUB reader). No zip crate is used, so a damaged archive
gives the Go result: the end record search in two blocks, the 16-bit record count, the
prefix (base offset) rule, ZIP64 records and extras, data descriptors with and without a
signature, the checksum rules, and `io.SectionReader` bounds (a size that overflows runs to
the end of the data). Inflate is `miniz_oxide` into one non-wrapping buffer, as in `filter`.

- Names and the comment are bytes, as in Go (a name need not be UTF-8).
- The modification time is read (the XLSX editor keeps it on a part it writes again).
- `Writer` is the part of Go `zip.Writer` that the XLSX editor uses: `CreateHeader` with deflate
  (`miniz_oxide` level 6, so the compressed bytes differ from Go; the contract compares the
  content), `Copy` of a raw entry, and the UTF-8 flag of Go. It does not write ZIP64.
- A corrupt deflate stream gives "flate: corrupt input" without the offset of Go.
- `read_partial` gives the bytes before an error. Go gives the bytes of each completed `Read`,
  so on an error the Rust bytes can be more. Only the format sniff reads them (64 bytes of an
  EPUB `mimetype`, which is stored).

Go `TestRecordZip` (`pkg/omnidoc/portzip_test.go`) records a text transcript (the comment, each
entry, and each read with the limits 2^26, 64 and 1) of the DOCX and XLSX samples, archives from
the Go writer (a prefix, a counted prefix), 33 hand-written archives (stored, deflated, wrong
sizes and checksums, data descriptors, unknown methods, ZIP64, comments, trailing data, wrong
counts and offsets) and 12 damaged variants of each. `crates/zip/tests/zip.rs`: **579 inputs (289
opened), 0 differences**.

Mutation check: 18 changes, 15 detected, 1 anchor not found. Not detected (equivalent): the
`len == size` stop of the first block (the second block gives the same error), and the
comment length check (the signature search already keeps the comment inside the block).

## Formats and format detection

`crates/omnidoc` is the public API crate. Its first part is `format.go` (the `Format` values,
`ParseFormat`, `FormatFromMIME`, `FormatFromPath`, `MIME`, the capabilities, `CanConvert`)
and `detect.go` (`DetectFormat`: magic bytes, OPC part names, compound files, gzip SVG, ISO
BMFF brands, then the extension, then the SVG and HTML sniffs).

- Go `Format` is a string type, so a caller can make any value; the Rust `Format` is an enum
  with `Unknown` for "". `CanConvert` of a value that is not a format cannot be expressed.
- `FormatFromMIME` does not call a port of `mime.ParseMediaType`: both Go paths give the
  lower-case, trimmed text before the first `;`.
- `gzip.rs` reads the start of a gzip stream as Go `compress/gzip` does (header flags, the
  512-byte name buffer, the header CRC, trailers, more than one member). On a corrupt deflate
  stream the Rust bytes before the error can be more than Go's (see "ZIP archives").

Go `TestRecordDetect` (`pkg/omnidoc/portdetect_test.go`) records `DetectFormat` with five
hints on each file under `testdata` and `pkg/*/testdata` (1 211 files), 104 built inputs
(OPC packages, EPUB `mimetype` variants, gzip streams, compound files, ISO BMFF boxes, RIFF,
PDF windows, the sniff patterns) and damaged variants, and a transcript of the word functions
(460 lines). `crates/omnidoc/tests/detect.rs`: **3042 inputs and 460 word lines, 0
differences**.

Mutation check: 16 changes, all detected (after inputs were added for the gzip header CRC, the
name buffer, the trailer CRC and the box size).

## The text, CSV, TSV, image and SVG frontends

`crates/omnidoc/src/frontends.rs`: the text, CSV and TSV frontends build the same HTML as Go
(byte for byte), the image frontend builds the same HTML page with the image as a `data:` URL,
and the SVG frontend makes one vector page. `Document::open_bytes_as` and the detection reach
them.

- `encoding/csv` is ported for the settings that omnidoc uses only (`LazyQuotes`, any number of
  fields). With these settings Go has no parse error, so the `omnidoc: parse csv` error path is
  not reachable and not ported.
- `image.DecodeConfig` is ported as the header part of each Go decoder
  (`image_config.rs`), with the Go error texts. The Go binary registers two WebP entries
  (`x/image/webp` with "RIFF????WEBPVP8" and `nativewebp` with "RIFF"); both use the same
  header reader, so any input that starts with "RIFF" is read as WebP.
- `strings.ToValidUTF8` is `utf8_chunks`: each run of bytes that are not UTF-8 is one U+FFFD.
- Go applies the open options in order, and the image frontend puts `WithPageSize` before the
  caller's options. `OpenOptions` records the size calls (`viewport_width`, `page_size`,
  `default_paged`) and replays them after the size of the image.
- The gzip reader (`gzip::read_all`) reads each member, as Go. The text of a corrupt deflate
  stream has no offset (as in `omnidoc_zip`).
- The text of an XML syntax error in an SVG is the `quick-xml` text.

Tests:

- Go `TestRecordFrontends` (`portfrontends_test.go`): 462 cases. They are text (13), CSV and
  TSV (25 each), images, and SVG. The images are the sample files, prefixes, changed bytes,
  each PNG colour type, GIF, animated WebP, zero sizes and HEIF. The SVG cases are every ninth
  resvg file, svgz, truncated svgz, svgz over 64 MiB, and damaged XML. For each case the test
  records the generated HTML, the open error or the pages, and two rasters.
  `tests/frontends.rs`: **462 cases, 0 transcript differences** (1 XML error text, by the rule);
  **532 rasters**: 0 over their bound. The bounds are a mean channel difference of 3 (worst
  0.61), 6 under 4096 pixels (243 rasters, worst 3.85), and 8 for JPEG (37, worst 7.43). Not
  compared: 8 rasters under 64 pixels and the 2 rasters of the accepted miter-limit Go defect.
- Go `TestRecordImageConfig` (`portimageconfig_test.go`): 352 crafted image headers (each
  error of each reader, every prefix of a paletted PNG, WebP and JPEG) and 62 gzip streams.
  `tests/image_config.rs`: **414 inputs, 0 differences**, and 2 flate texts without the offset.

Mutation check: 33 changes over `frontends.rs`, `image_config.rs` and `gzip.rs`, all detected
(after inputs for the RST7 marker, an animated WebP with a correct RIFF size, a non-key VP8
frame, a JPEG of width 0 and an svgz over the limit were added).

## Markdown

`crates/omnidoc/src/markdown.rs`: `to_html` gives the Go page (the same head and style sheet,
then the body). The body comes from `comrak` with the extensions that Go enables in goldmark
(table, strikethrough, task list, autolink) and raw HTML on. A table cell is written as
goldmark writes it (`style="text-align:…"`, not `align`). The nesting limit (a line that opens
more than 1024 block markers, outside a fenced block) is a port of the Go scan, with the Go
error text.

The HTML differs from goldmark in 8 of the 774 recorded cases. Each is listed by name, with
the reason, in `tests/markdown.rs`:

- spec 226 and 635: goldmark keeps the spaces before a hard line break.
- spec 602: comrak finds a `www.` autolink inside `<…>`.
- GFM table 13: goldmark reads a `--` line as a table delimiter row.
- linkify 11: comrak writes `'` in an href as `&#x27;`.
- `pkg/internal/webp/testdata/README.md`: goldmark links an e-mail address in another span.
- nesting at 1024 lists: comrak stops nesting at 100 levels (the text stays).
- invalid UTF-8: comrak reads U+FFFD; goldmark keeps the bytes.

Accepted by the owner on 2026-12-03 (see `PARITY-CONTRACT.md`).

Tests: Go `TestRecordMarkdown` (`portmarkdown_test.go`) records 774 cases: the CommonMark spec
examples of goldmark, its GFM extension examples, the Markdown files of the repository and
nesting cases. For 102 of them it also records the open result and two rasters.
`tests/markdown.rs`: **HTML equal 757 (68 by the syntax rule), 8 listed differences, 9 equal
nesting errors, 0 transcript differences; 200 rasters, 0 over the bound** (3, and 6 under
4096 pixels; worst 4.55, a 534 × 5496 page). Rule "fused multiply-add": 1 document.

Rule "fused multiply-add": Go on arm64, where the recordings are made, fuses
`min + surplus*(span/flex)` in the auto table layout into one FMA. Go on amd64 and on 32-bit
arm (the dashboard board) does not, and Rust does not. In the table of
`testdata/fonts/PROVENANCE.md` the column width is 117.808 fused and 117.80799999999999 not
fused (checked with `math.fma`), and a header wraps in Rust. The layout recorder now includes
this document, and `omnidoc-layout-css` `tests/layouts.rs` has the same counted rule. A run
of the Go recorder as amd64 could not be done: Rosetta is not installed.

Mutation check: 21 changes over `markdown.rs`, all detected (after the cases `+` and `1)`
markers, a longer closing fence, a two-backtick line and an aligned table were added).

## XLSX reader

`crates/xlsx` is `omnidoc-xlsx`, a public crate: `Workbook::open` and `Workbook::open_bytes`
give the sheets with the cells (text, typed value, formula, style), merges, row heights and
styles, column widths, hidden rows and columns, frozen panes, conditional formats, the auto
filter, hyperlinks and comments. `numfmt` (Go `pkg/internal/numfmt`) and `coords` are public
modules. Maps of Go are `BTreeMap` and `BTreeSet`, so the order is the row or column order.

The XML reader is `quick-xml`. `dom.rs` (`crates/xml`) is the tree that Go reads with `etree`;
`unmarshal.rs` has the rules of `encoding/xml` `Unmarshal` that change a result: a field
matches by local name; a repeated element is read again into the same struct; a number that
does not parse fails the whole part, with the Go error text; an empty number is 0. A part
that is not well-formed fails at the same point as in Go, but the error text is from
`quick-xml` (rule "XML error text").

Intended divergences:

- `column_name` above 8 letters: Go panics (an index out of range); Rust gives the letters.
- `omnidoc_xml::case::to_upper` keeps a character whose upper case has more than one character (Go
  `unicode.ToUpper` does the same; `str::to_uppercase` does not).
- Cancellation: Go `OpenBytes` takes a context and checks it between sheets. The Rust reader
  has no context (see "Cancellation").

Tests: Go `TestRecordXLSX` (`pkg/xlsx/portxlsx_test.go`) records 564 workbooks: the 12
sample files, the generator fixtures and the fixtures of the Go tests, 60 crafted workbooks
(one or more for each Go trap: wrapping numbers, bad and empty numbers, NaN and huge serials,
repeated elements, prefixes, CRLF, CDATA, a 256 MiB part, damaged packages), and each
of these with each XML part cut in half. It also records 2505 calls of the helper functions
(`numfmt`, cell references, ranges, formula shifts, column widths, serials, `parseRef`).
`tests/reader.rs`: **564 workbooks: 497 equal transcripts, 67 by rule "XML error text", 0
differ; 2505 function calls, 0 differ.** The transcript has every field of the workbook,
with each float as its bits.

Mutation check: 24 changes over the crate; 23 detected. The one that stays
(`c.row >= 0 && c.col >= 0` to `c.row >= 0`) cannot change a result: `parse_ref` gives both
values or neither.

## XLSX frontend

`crates/omnidoc/src/xlsx.rs`: the visible sheets (or the sheets that `OpenOptions::sheets`
names, in that order) as HTML tables, with the Go head and style sheet, a heading for each
sheet when there is more than one, merges as `colspan` and `rowspan`, and the Go inline
styles. A name that no sheet has fails with `ErrorKind::SheetNotFound` and the Go text.
`OpenXLSXFile` is `Document::open` (the format comes from the extension or the content).

Tests: Go `TestRecordXLSXFrontend` (`portxlsxfront_test.go`) records 32 cases: the sample
files, the generator fixtures, sheet selections (one, reversed, hidden, twice, missing,
empty, spaced) and crafted workbooks (styles, overlapping merges, escaping, empty sheets,
duplicate names, damaged packages). `tests/xlsx.rs`: **32 cases, 0 transcript differences;
52 rasters, 0 over the bound** (3, and 6 under 4096 pixels; worst 4.12, a small raster).
Mutation check: 18 changes over `xlsx.rs`, all detected.

## XLSX editor

`crates/xlsx/src/edit/` is the editor of `omnidoc-xlsx`: `File::edit` (Go `Edit`) and
`File::new` (Go `New`), `File::save`, the sheet list (`add_sheet`, `delete_sheet`,
`move_sheet`, `sheet_names`), and `SheetEdit` from `File::sheet` for the values, formulas,
rows, columns, merges, views and styles of a sheet, and its notes (`comments`, `set_comment`,
`remove_comment`), links (`hyperlinks`, `set_hyperlinks`), conditional formats
(`conditional_formats`, `set_conditional_formats`) and auto filter (`auto_filter`,
`set_auto_filter`, with the `_xlnm._FilterDatabase` name). On the `File`: the pivot tables
(`pivot_tables`, `add_pivot_table`, `remove_pivot_tables`; `PivotTable`, `PivotLocation`,
`PivotValueField`) and the defined names (`defined_names`, `set_defined_names`). A part that the editor does not change is
copied raw; a changed part is written from its tree (`dom.rs`, the `etree` rules of Go:
escapes, empty elements, attribute order, `SetText`). The XLSX writer of tinycld will use this
API.

Intended divergences:

- `SheetEdit` borrows the `File` (`&mut`), so one sheet is open at a time. A Go handle stays
  valid after other edits; in Rust, call `File::sheet` again.
- A part with no root element: Go panics (a nil pointer); Rust gives the zero value of a read
  and an error from a change (rule "Go panic").
- `set_date` takes a UTC time (`DateTime`); Go converts any zone to UTC first.
- No cancellation (Go `Save` takes a context; see "Cancellation").
- Go `reflect.DeepEqual` tells a nil slice from an empty one, so a typed filter column or rule
  that was read and changed from nil to empty (or back) does not match its raw form in Go. A
  Rust `Vec` has one empty value; the harness never makes this difference.
- `PivotTable::axis_sort` is a `BTreeMap`: Go ranges over a map, so with two bad sort entries
  the error names a random one in Go and the first by name in Rust.
- A default data field name from an aggregation that starts with a character of more than one
  byte: Go writes bytes that are not UTF-8 and the parse of the table part fails; Rust gives the
  same error at the same step (`xlsx: part …: xmlpart: invalid UTF-8`), with a shorter text after
  `xmlpart: `.
- A raw rule, filter column or filter extra with no root element: Go panics (a nil pointer);
  Rust gives the error `xmlpart: the fragment has no root element`.
- The zip bytes differ (another deflate encoder); the part names, their order and their
  content are the same.

Quirks kept: a cache name is matched to a date header with the 13 date layouts of Go
`cacheNameLayouts` through `parse_date` of `crates/xlsx/src/time.rs` (Go `time.Parse` for date fields:
the two-digit year rule, padded and unpadded fields, month names in any ASCII case, a space that
matches more spaces); a text,
CDATA or attribute value with a character that XML does not allow is a parse error
(`illegal character code U+0001`), as Go `encoding/xml` gives it; a duplicate zip name keeps the first entry; an empty `definedNames` is removed with no
change to the dirty state; Excel's default row height is 12.75 pt for Arial 10, else 15 pt.

Tests: Go `TestRecordXLSXEdit` (`pkg/xlsx/portedit_test.go`) runs scripts of edit operations
on 40 workbooks (the samples, the generator fixtures, the fixtures of the Go tests, crafted
packages with no styles, shared strings, column ranges, views, the 1904 date system, no
`sheetData`, parts with no root, damaged parts and a DOCTYPE) and on `New`: a probe of every
fact, a broad change script, sheet operations, hiding every sheet, defined names through
rename, move and delete, and 16 small cases with snapshots of the parts after each step. Each
operation records its result or error text; each save records each part (name and content)
and the reader dump of the saved package. Each workbook also gets a feature script (notes,
links, conditional formats, auto filters, with the error paths: a bad reference, no URL or
location, the 2079-character URL limit in characters, a bad or repeated column, two filter
kinds, a custom filter of 0 or 3 comparisons, a damaged raw fragment) and a round trip that reads
each feature of each sheet and writes it back; 9 more small cases cover strict relationships,
repeated relationship ids, two comments relationships, an `VML` content type in capitals, link
relationships with no `hyperlinks` element and a `_FilterDatabase` name with spaces.
Each workbook also gets a pivot round trip (read, remove, add again) and a defined-name round
trip. A pivot script on `New` adds 19 tables (every option, cache names in each date layout,
numbers with commas and in hex, repeat counts) and every error path; 22 crafted pivot packages
cover the reader (bad numbers, damaged parts, `dataOnRows` with and without a position, the
placeholder on rows, indices out of range, repeated elements, the `pivotCaches` fallback,
`cacheId` and `rId` at the limit of `i64`, calculated cache fields, a cache with records that
the workbook does not list), with the Go test fixture `calcPivotFixture`.
`tests/edit.rs`: **333 cases, 18 359 operations, 0 differ** (293 Go panics and 103 XML error
texts by rule).

Mutation check: 61 changes over `edit/`; 57 detected. The 4 that stay cannot change a result:
the second `invalidate_calc` (the first removed every entry), `>` to `>=` in
`insert_col_sorted` (a range that starts at the column covers it), `select_tab` on a sheet with
no view (nothing to change), and `c0 < 0` in `cells` (`parse_ref` gives both values or
neither). 38 changes over the feature writers (`features.rs`, the dxf builder); 35 detected.
The 3 that stay cannot change a result: `path_dir` and `rel_path` on a path that starts with
`/` or a target that is a directory (part names are never like that), and `&quot;` in a note
(`set_part` parses the bytes, so the writer escapes the quote again). 55 changes over the pivot code, the
date parse and the character check; 52 detected. The 3 that stay cannot change a result: a
change that does nothing, `added.remove` in `drop_part` (a dropped part is in `deleted`, and a
new write parses the part again), and the leap-year rule (a parsed date that is not valid
never equals the date of a header).

## XLS reader

`crates/xls` is `omnidoc-xls`, a public crate: `open_bytes` reads a BIFF8 or BIFF5/BIFF7 workbook
from its compound file into the `Workbook` of `omnidoc-xlsx`; `is_xls` is the format test.
`Error` has one variant for each Go sentinel (`ErrNotXLS`, `ErrEncrypted`,
`ErrUnsupportedVersion`, `ErrCorrupt`, `ErrTooLarge`), with the Go text; `Error::Sheet` is the
`sheet %q: %w` wrapper and `Error::root` gives the sentinel past it.

- The code pages that `encoding_rs` has (866, 874, the CJK code pages, 1250 to 1258, Mac Roman
  and Mac Cyrillic) decode through `encoding_rs` as it is (rule `xls-codepage-encoding-rs`).
  The DOS code pages that it does not have (437, 850, 852, 855, 858, 860, 862, 863, 865) are
  tables in `charmap.rs`, generated from Go `x/text` by `TestGenXLSCodePageTables`
  (`OMNIDOC_GEN_XLS_TABLES=<file>`).
- The Go Latin-1 fallback of `decodeBytes` is not ported: the `x/text` decoders that it wraps
  never return an error.
- No cancellation: Go checks the context before each sheet and every 4096 records. Not ported
  (see "Cancellation").

Quirks kept: font index 4 reads record 3 (the Go `ifnt >= 4` test); a cell outside the grid of
the XFs keeps its own `style_id`; a padding cell with an XF past the table gets XF 0; a LABEL
whose string is cut keeps the characters before the cut. (The STRING of a formula: fixed, rule
`xls-formula-string`.)

Tests: Go `TestRecordXLS` (`pkg/xls/portxls_test.go`) records `IsXLS` and the reader dump of the
two samples, 64 stream mutations and 16 file mutations of each, 47 crafted streams (every cell
record, SST across CONTINUE records with a change of width, phonetic data, the count limit,
every style field in BIFF8 and BIFF5, palettes, sheet facts, the sheet list with charts, VBA,
embedded substreams and states, BIFF5 in code pages 1251, 932, 936, an unknown and 1252, each
error path) with 24 mutations each (none for the empty stream and the grid at the cell cap), and 8
containers. A dump
past 1 MiB is kept as its length and FNV-1a hash. `TestRecordXLSCodePages` records the decoder
on 33 code pages: all 256 bytes, CJK text, 300 random strings each, and every pair with a lead
byte of 0x80 or more for the 4 CJK code pages. `tests/reader.rs`: **1297 workbooks (903 errors),
0 differ; 141 566 code-page inputs, 0 differ**. `TestRecordXLSFrontend` records 12 frontend
cases (the samples, sheet selection, a missing sheet, 6 bad files); `tests/xlsx.rs`
`xls_frontend`: **12 cases, 0 transcript differences; 8 rasters, 0 over the bound**.

Mutation check: 73 changes over the crate; 69 detected. The 4 that stay cannot change a result:
the `bad` test in `string_body` (`chars` gives "" at the end of the data), a short `u16` that does
not move to the end (each caller checks `bad`, or the string is "" both ways), the `0x7F` test of
the tab colour (index 0x7F has no RGB), and the display table (the formats that only the full
table has show as General either way).

## EPUB

`crates/omnidoc/src/epub.rs` is Go `pkg/internal/epub` and `epub_frontend.go`: `Book::open_bytes`
reads the container (each part capped, and the total), `container.xml`, the package document and
the spine; `book_to_html` is the merged document with the cover section; `EpubLoader` gives the
parts to the HTML pipeline unless the caller gives a loader.

- Chapter markup, stylesheet references and style blocks are bytes: Go keeps the bytes of a part
  as they are, so a chapter that is not UTF-8 goes to the HTML parser unchanged.
- The tag scan is Go `regexp` through `regex::bytes`: `[^>]` and `.` match any byte (Go matches
  an invalid byte as U+FFFD), `\s` is written as the Go set `[\t\n\f\r ]`, `\b` is ASCII, and
  `(?i)` folds as Go does (`<lin\u{212A}` is a link, `\u{17F}tyle` a style).
- `omnidoc_xml::unmarshal::root` reads a root element as `xml.Unmarshal` does: the tokens before
  it are skipped, a DOCTYPE is ignored, the bytes after the root are not read, and an `<?xml?>`
  declaration of another version or encoding is an error. Its error texts are not the Go texts
  (the rule of the XLSX reader: equal up to `malformed package document: `).

Tests: Go `TestRecordEPUB` (`pkg/internal/epub/portepub_test.go`) records the book fields or the
error, and `Resource` on a list of references, for the 13 fuzz seeds, 41 crafted books (both cover
conventions and their precedence, a cover in the spine or in a chapter, repeated ids, `linear`,
two `metadata` and `spine` elements, a DOCTYPE with bytes after the root, a declared encoding
and version, entities, nested titles, `/` part names, two root files, the tag scan in upper
case, with Unicode case folding, with bytes that are not UTF-8, without an end tag), the total
budget at 7 values (with the exact limit), and 80 damaged containers. `tests/epub.rs`: **141 cases (84 errors), 0
differ** (2 XML error texts by rule). `TestRecordEPUBFrontend` records 12 frontend cases (the
specimen, encrypted, the cover conventions with PNG and SVG covers, a cover shown by a chapter,
an escaped title, no title, bad files); `epub_frontend`: **12 cases, 0 transcript differences; 18
rasters, 0 over the bound**. Mutations: 42, 40 detected; the 2 others are equivalent (the `"."`
content directory, and the `cover_in_spine` guard before the chapter scan).

## PPTX

`crates/omnidoc/src/pptx.rs` is Go `pkg/internal/pptx` and `pptx_frontend.go`.
`Presentation::open_bytes` reads the package, the presentation part (by `xml.Unmarshal` rules:
a repeated `sldSz` is read again, the first number that does not parse is the error, and `id`
and `r:id` have the same local name, so the later one is the relationship id), the
relationships, and each visible slide. The slides, layouts and masters are streamed as Go
streams them: each `sp`, `pic` and `graphicFrame` at any depth, with the tokens of
`omnidoc_xml::decoder::Decoder` (Go `Decoder.Token`: `unexpected EOF` in an element, the checks
of the `<?xml?>` declaration, a sticky error). `presentation_to_html` is the page of each slide
with each shape at its position; the slide size is the page size, before the size options of
the caller.

- The model is Rust: `Bullet` and `Option<Align>` are enums (Go strings), a picture is
  `Option<ImageRef>`, and the level is `i64` (Go `int`).
- Quirks kept: a paragraph in a run (`a:p` in `a:r`) is read into the same paragraph; the first `off`
  attribute that parses is used.
- Go `firstRelOfType` iterates a map, so with two relationships of one type Go takes either.
  Two relationships of a type that a part has once are now an error (rule
  `pptx-single-rels`).
- Go defect not reproduced: a bulleted paragraph with a negative `lvl` (or a `lvl` at a limit of
  `int`, where `lvl + 1` wraps) makes `writeBulletRun` index `stack[-1]`, and Go panics. The
  port closes only the open lists, and the item has no list (`negative_level_does_not_panic`).
- A repeated attribute is malformed XML: the shared tokenizer rejects the part (Go reads it).

Tests: Go `TestRecordPPTX` (`pkg/internal/pptx/portpptx_test.go`) records the presentation fields
or the error for the 8 fuzz seeds, 40 crafted packages (placeholder frames from the master and
the layout by exact key, type and index, frames of the layout overlaid on the master, paragraph
and run properties with bad attributes, line breaks, CDATA and comments in text,
tables with spans and merges, pictures by missing, external, wrong-type, empty and absolute
relationships, the slide size with repeated, negative, bad and out-of-range values, the
presentation found by `officeDocument`, the order of `sldId`, hidden slides, malformed and
truncated slides, a slide over the part cap, an XML declaration of another encoding), and 120
damaged packages.
`tests/pptx.rs`: **168 cases (72 errors), 0 differ** (6 XML error texts by rule: the context
`not a pptx file: a:p: ` and so on is equal). `TestRecordPPTXFrontend` records 11 frontend cases
(the specimen, the reading order, nested and numbered lists, a table with spans, PNG, JPEG and SVG pictures, a wide
slide, the default size, an empty deck, bad files); `pptx_frontend`: **11 cases, 0 transcript
differences (1 XML error text by rule); 16 rasters, 0 over the bound**. `TestRecordSniff` records
`http.DetectContentType` for each signature with 9 variants and 2000 random inputs;
`tests/sniff.rs`: **2507 inputs, 0 differ**. Mutations: 58, 50 detected; the 8 others are
equivalent (two forms of a part path that resolve to the same part, the `"."` directory of the
package, a span of 1, which is the default, and four that choose among repeated attributes,
which the tokenizer rejects).

## RTF

`crates/omnidoc/src/rtf.rs` is Go `pkg/internal/rtf` and `rtf_frontend.go`. `to_html` is Go
`ToHTML`: the tokenizer, then the converter (character and paragraph formats, the font, colour
and style tables, hyperlink fields, lists, tables, PNG and JPEG pictures as data URIs, the page
geometry, the cp1252 and `\u` escapes). Text is bytes, as in Go: a document in UTF-8 reads
correctly, and `\ansicpg` is not read. `Format::Rtf` gives the HTML to the HTML pipeline; the
log messages are `tracing` warnings.

Go defects not reproduced (each is a `fixed/` case with its own check in `tests/rtf.rs`):

- A control-word parameter saturates at the limit of `i64`. Go `int` wraps.
- `\u` out of the range of a character is U+FFFD. Go truncates it to 32 bits.
- `\binN` data is skipped (and, in a picture, is the picture data). Go reads it as RTF.
- The `\u` alternative characters are skipped in each destination. Go skips them only in the
  body text, so a font name, a style name and a list marker keep a `?`.
- A font name is escaped in the `style` attribute. Go writes a `"` into the attribute.
- `HYPERLINK \l` (a bookmark) is plain text. Go links to the bookmark name.
- `HYPERLINK` is found in the instruction as it is. Go takes the offset in the upper-case text,
  which is wrong when the upper case has another length.

Tests: Go `TestRecordRTF` (`pkg/omnidoc/portrtf_test.go`) records the HTML or the error and
the log messages of `rtf.ToHTML` for the 30 fuzz seeds, 33 crafted documents (each part of the
converter, malformed escapes, pictures with bad data, stylesheets with `\cs` entries, nested
fields, a BOM, bytes that are not UTF-8), 6 documents of the project's own RTF writer, and 180
damaged documents. `tests/rtf.rs`: **254 cases (31 errors, 7 fixed by rule), 0 differ**.
`TestRecordRTFFrontend`: **18 cases, 0 transcript differences; 32 rasters, 0 over the bound**.
The case with the font Arial is not a frontend case: on macOS Go `sysfont` gives "Arial
Unicode MS" for it and falls back, and Rust finds Arial (see the OS fonts). Mutations: 64, 58
detected; the 6 others are equivalent (an empty text token, the order of two flushes that give
the same order, empty runs, the `;` of a style name that the split already removed).

## DOCX

`crates/docx` (`omnidoc-docx`) is the public reader of Go `pkg/docx` (`parse.go`,
`parse_styles.go`, `numbering.go`, `footnotes.go`, `parts.go`, `zip.go`), with an idiomatic model:
an `Option` for each property that a document can leave out (Go `HasX` flags), enums for the
paragraph and run children (Go structs with one pointer set), and a `Box` for the rare large
properties. The reader reads each part with `omnidoc_xml::ns::NsDecoder`, the tokens of Go
`xml.Decoder.Token` with the namespace prefixes resolved. `crates/omnidoc/src/docx.rs` is Go
`pkg/internal/style` (the cascade), `pkg/internal/cssbox` (the lowering to boxes) and
`docxDocument`: the page size and the margins go to the layout as an `@page` rule, the default
header and footer as running elements, and the layout has the bundled fonts only (as Go).

Go defects not reproduced (each is a `fixed/` case with its own check):

- A relationship target that starts with `/` is from the package root. Go joins it to the
  directory of the part.
- Tables, content controls and revisions that nest deeper than 64 levels are the error
  `TooDeeplyNested`. Go reads any depth (the fuzz seed has 20000 tables in tables).
- An element with a repeated attribute is malformed XML. Go accepts it.
- A `w:vMerge` with no value continues the merge (ECMA-376 §17.4.85; Word writes it so). Go
  reads it as a restart, so merged cells of Word tables are not merged. The recorders give Go
  the same document with `w:val="continue"` written (`portDocxGoInput`).
- A cell with no `w:vMerge` ends the merge of its column. Go keeps it open, so a later continue
  cell extends a merge above an unmerged cell.
- A list level above 8 nests at level 8. Go makes a container for each level up to `ilvl`.
- A `gridSpan` above 1000 is 1000, as the HTML `colspan` limit, in the lowering and in the table
  layout (which now caps the spans of each frontend). The grid of a table also has a budget
  (owner decision, 2026-12-04): at most 2^22 slots (rows × columns) and 2^16 columns. A cell that
  does not fit is dropped (with a log line, rule `table-grid-budget-log`), and a `<col>` column
  past the limit is not made. Without it, a first
  row of 1000 cells with `colspan="1000"` and 5000 short rows makes 10^9 slots; with it, the
  document opens and rasters in 0.1 s (`tests/limits.rs`, unit tests in `table.rs`). Go keeps 2000000000, and its layout of the
  fuzz seed uses many gigabytes (a frontend run used 133 GB). Rust lays out and rasters it in
  less than 0.2 s.

The shared XML tokenizer now rejects a name that is not an XML name (`<w:right="1"`,
`1mlns:m=`, `w<rsidR=`), as Go does: quick-xml takes the bytes of a tag to white space as its
name. All the readers that use it are rechecked (full suite).

Tests: Go `TestRecordDOCX` (`pkg/omnidoc/portdocx_test.go`) records a canonical dump of the
model, or the error, for the `gendocx.Core` fixtures, the 13 external documents, 5 documents of
the project's own DOCX writer, crafted packages (each part of the reader, malformed parts,
damaged packages), the fuzz seeds, and 4 damaged copies of each. `crates/docx/tests/docx.rs`:
**340 cases (204 errors, 158 XML error texts by rule, 6 fixed), 0 differ**. An XML error is
compared by its context, as the two tokenizers stop at other places in a malformed part.
`TestRecordDOCXBoxes` (`portdocxbox_test.go`) records the box tree, the running boxes and the
`@page` rules; `tests/docx_boxes.rs`: **356 cases, 141 opened by Go (3 fixed), 0 differ**.
`TestRecordDOCXFrontend`: **99 cases, 0 transcript differences (25 XML error texts by rule);
132 rasters, 0 over the bound (worst 1.76)**. Each case of the frontend was run alone under a
memory cap of 2 GB: the largest is 13 MB in Rust. Mutations: 79, 75 detected; the 4 others are
not tested or equivalent: the 256 MiB cap of one part (a case needs a larger part), the namespace
test of the `body` end tag (a foreign start is skipped with its content), a hyperlink target set
before the relationships are resolved (the reader never sets one), and the comment end marks
that the lowering ignores anyway.

## DOCX writer

`crates/docx/src/write.rs` is the writer of Go `pkg/docx`: `Document::to_bytes` (Go `Bytes`),
`Document::save`, `Document::add_image` (Go `AddImage`) and `default_styles` (Go
`DefaultStyles`). So a caller can read a document, change the model and write it, or build a
document from `Document::default()`, as with the XLSX editor. The parts are the same text as Go
in the same order; the archive is `omnidoc_zip::Writer` (deflate of `miniz_oxide`, so the
compressed bytes are not the Go bytes). A package larger than 4 GB is `ErrorKind::TooLarge`: the
ZIP writer has no ZIP64. Go `ctx` (checked between parts) is not ported.

Intended difference (not in Go): Go dropped each element that the model does not read, so a
read and a write lost them. Rust has a second read mode, `ReadOptions { keep_unknown: true }`
(`Document::open_bytes_with`), that keeps each such element at body, cell, paragraph,
revision and run level as a `RawXml` node (`Block::Unknown`, `ParaChild::Unknown`,
`RunContent::Unknown`): the source text, with the inherited namespaces other than `w` and `r`
declared on it (`NsDecoder::capture_element_in`). The writer writes it at its place; the
lowering of `crates/omnidoc` skips it. `omnidoc_docx::Editor` (not in Go) reads in that mode
and saves into the source package: a part whose render from the current model equals its
render from the model as read keeps its stored ZIP entry, and the parts that the model does
not read are copied. `Document::open_bytes` and the render pipeline read as Go does; their
output does not change. The writer takes the name of the main part (`parts_for`): the editor
writes a main part such as `word/document2.xml` under its own name, with the relationship
targets relative to its directory; `to_bytes` writes `word/document.xml` as before. In that
mode the reader also fills the `kept` field (`Kept`, not in Go) of the elements that it reads:
the unread attributes, the property children as written, the content controls and the image
frame; and the root of each part (`SourceFormatting`). The writer merges them with the model
(`crates/docx/src/keep.rs`). Without them it writes as Go does, with one change: a new drawing
gets an id above each `wp:docPr` id in XML that the writer copies (`mc:AlternateContent` in
both modes), where Go numbered from 1 and could repeat an id.

Intended difference (not in the port of Go): the reader as ported read only the relationships
of the main part. A drawing in a header, footer, note or comment names an id of the
relationships of its own part, so the writer checked it against the wrong part: the write
failed (`DrawingMedia`, when the id named the header itself) or named another image, and no
relationships part was written for a header. A hyperlink in such a part took the URL of the
main part's id. Now the reader reads the relationships of each such part in both modes
(`HeaderFooter::rels`, `Notes::rels`, `Document::comment_rels`) and resolves the hyperlinks of
the part with them; the writer checks each drawing in its own part, writes the relationships
part of each part that has relationships, and adds a hyperlink or image relationship to the
part that holds it (`Document::add_image_in`). The notes and comments parts are written at the
target of their main relationship (before: always `word/footnotes.xml`, `word/endnotes.xml`,
`word/comments.xml`, which broke a package whose relationship named another part).
`Document::add_image` keeps the first bytes of a media part that is already there, also when
no relationship of the part names it (before: replaced). The render does not use the
relationships of the parts yet (`docs/DOCX.md`).

Go defect not reproduced: Go sorts the relationship ids "rIdN" by number and other pairs as
text. That is not a total order when an id that starts with "rId" is not a number ("rId1x" with
"rId2" and "rId10"), so the Go order of the relationships part then depends on the sort
algorithm. The port uses a total order (`rel_order`): the numbered ids by number, and the other
ids before or after them as text. Rule `rels-order` in `tests/write.rs` compares the lines of
that part as a set and checks that the numbered ids are in ascending order.

Go defect not reproduced: Go writes the characters that XML 1.0 does not allow (C0 controls
other than tab, line feed and carriage return, U+FFFE, U+FFFF) into text and attributes, and a
consumer cannot read the part. The escapes of the port drop them (`is_xml_char`). Rule
`xml-chars` in `tests/write.rs` removes them from the Go transcript before the compare.

Tests: Go `TestRecordDOCXWrite` (`pkg/omnidoc/portdocx_test.go`) records the parts of
`docx.Bytes` (the XML parts as text, the others as length and hash), or the error, for each
package of the reader corpus that Go reads, crafted packages for the writer (escapes, odd
relationship ids, media extensions, properties that the corpus does not have) and documents
built in code (`portDocxBuilt`; `tests/write.rs` builds the same models): hyperlinks with only a
target, `AddImage` twice, headers and footers with no relationship or one of the wrong type, a
zero section, the highlight names, empty previous states of changes, and the four invalid
documents. `crates/docx/tests/write.rs`: **138 cases (12 errors, 1 by rule rels-order, 1 by rule
xml-chars), 0 differ**; each written package reads again. Mutations: 53, 52 detected; the other
changes the place of the ids such as "rId1x", which the rule does not compare.

## The Document API (HTML and PDF)

`crates/omnidoc/src/document.rs` has `Document`: `open`, `open_as`, `open_bytes`,
`open_bytes_as`, `open_reader`, `open_html_file`, `open_html_bytes`; `page_count`,
`page_size`, `all_pages`, `rasterize_page` (with the fit to `max_width_px` and
`max_height_px` of Go `fitRaster`), `rasterize_pages` (threads, results in input order).

- Go functional options (`WithPageSize`, …) are the builder `OpenOptions`; `RasterOptions` is a
  struct, as in Go.
- No `context.Context`: an open or a raster cannot be cancelled (see "Cancellation").
- `RasterizePageRegion` (`NewRegion` of the raster backend) is not ported (see "Region
  rendering"). All the frontends
  are ported (later leaves), and `ErrorKind::NotPorted` was removed with the HTTP loader.
- A panic in the layout is caught and logged, and the document is one empty page, as in Go.
- The text of an error of the file system is the Rust text (`No such file or directory (os
  error 2)`), not the Go text.
- `RasterDevice` takes 65 535 pixels at most on each side (`vello_cpu`); a larger page under
  the Go pixel cap is an error.
- `omnidoc_pdf::Error::Context` is new: Go wraps a parse error as `pdf: %w (xref rebuild also
  failed: %v)` and `pdf: no trailer found: %w`. The old `annotate` dropped the note for an
  error that was not `Malformed`, and the text of the first was not the Go text.

Go `TestRecordDocument` (`pkg/omnidoc/portdocument_test.go`) records 95 cases: the core PDF
fixtures (with `/Rotate` 180 and 270 variants), the PDFs of `testdata/external`, the HTML
showcase with five option sets and through `Open`, 10 HTML documents (canvas backgrounds,
`@page` sizes, empty, tall, wide, too deep) with four option sets, and four byte inputs. The
transcript has the open error or the format and page count, then for pages 0 to 2 the size and
six rasters (DPI, the fit sizes, a background, the pixel cap), a raster at the default DPI for a
small page, and `RasterizePages` with an index out of range. `crates/omnidoc/tests/document.rs`:
**95 cases, 0 transcript differences; 555 rasters with a mean channel difference of 3 or less
(worst 2.26)**. Counted rules (the test file has the reasons): 23 rasters under 64 pixels,
5 JPEG, 18 image pages at about 1/20 scale, 20 with the translucent canvas.

Mutation check: 13 changes, all detected (after inputs for the default DPI, `/Rotate 270` and
the pixel cap were added).

## Structure writers

`crates/omnidoc/src/write/`. A reflow document now keeps its box tree (`Renderer::Reflow { root }`,
Go `reflowRenderer.root`); an SVG document has none and a writer gives `ErrorKind::NoStructure`.
The structure of a PDF comes from extraction (see "PDF structure extraction").

- CSV and TSV (`csv.rs`): the field rules of Go `encoding/csv` (quotes for the separator, a
  quote, a line end, a white space first, and `\.`).
- The occupancy grid of a table (`boxwalk::build_occupancy_grid`) has the budget of the layout:
  2^22 slots. A cell that makes the grid larger is dropped and logged (one line for each table).
  Go has no limit: one cell of
  `colspan=1000 rowspan=65534` takes more than 4 GB in Go (rule `fixed/huge-span`).

- Markdown and plain text (`markdown.rs`), with `max_bytes` (cut at a character boundary) and
  `image_dir` / `image_ref` (`images.rs`: each `data:` image to a file named by the start of its
  SHA-256). The extension comes from the media type before `;`; Go `mime.ParseMediaType` also
  rejects some parameter lists (a repeated name), and then gives `.img`.
- HTML (`html.rs`): spans are attributes of the cell, so no occupancy grid is made.
- RTF (`rtf.rs`): images are `\pict` PNG or JPEG data; GIF, HEIC and WebP are decoded and
  written as PNG (`imageconv.rs`). A cancel of Go `ctx` between blocks is not ported
  (see "Cancellation").
- DOCX (`docx.rs`): the walk builds an `omnidoc_docx::Document` (curated styles, a bullet and a
  decimal list definition, one numbering instance for each ordered list) and writes it with
  `to_bytes`. PNG, JPEG and GIF are embedded as they are; HEIC and WebP are written as PNG.
  The table uses the occupancy grid (`GridCell` now has its first row and its spans): a
  `gridSpan` for a column span, `vMerge` restart and continue for a row span.
- XLSX (`xlsx.rs`): one sheet for each table, named from its caption; a span is a merged
  range, a header cell has the bold style, and a text that is the shortest form of a finite
  number is a number cell. The package is written by the writer itself, as in Go (the
  `omnidoc-xlsx` editor writes shared strings and other parts, so its bytes are not the Go
  bytes).
- PPTX (`pptx.rs`): each `h1` and `h2` starts a slide with the heading as its title; the blocks
  after it are a text box, a native table or a picture. The runs of a table cell are made when
  the slide is written, as in Go, so the log lines of a cell come in the same order.
- EPUB (`epub.rs`): chapters at each `h1`, a `nav.xhtml`, and the chapters written by the HTML
  writer in its XHTML form. As in Go, each chapter is written from a new container box that holds
  the blocks of the chapter; Rust has to copy the blocks into it (`BoxNode` owns its children),
  so the peak memory is the tree and one chapter (follow-up: let the HTML writer take a list of
  blocks). The bodies and the text that the EPUB writer escapes have no character that XML does
  not allow (rule `xml-chars`).
- Go defects not copied (named rules in `tests/write.rs`):
  - `plain-text`: in plain text, Go writes the cells of a table as Markdown (escapes, `**`,
    `<br>`, `\|`) and the alt text of an image with its Markdown escapes. Rust writes plain
    text: the blocks of a cell joined by a space. The plain text of a document with a table or
    an image is not compared (98 cases); `fixed/plain-text` has the Rust result.
  - `cell-image-export`: Go writes a table cell with no `ImageSrc` hook, so with `ImageDir` a
    `data:` image in a cell stays inline. Rust writes it to a file. Not compared for 5 cases;
    `fixed/cell-image-export` has the Rust result.
  - `rtf-cell-blocks`: Go writes the blocks of a table cell in RTF with nothing between them
    ("b" and "c" become "bc"). Rust puts `\line` between them, as `<br>` in HTML. The test
    compares the RTF without the `\line ` controls of a cell, with the groups around them
    joined as Go joins its runs (5 outputs).
  - `docx-data-uri`: Go WriteDOCX loads an image only through the resource loader of the
    document, so a `data:` image of a document with no loader (HTML opened from bytes) is its
    alt text. A `data:` URL needs no loader (Go WriteRTF and the layout load it with
    `resource.LoadDataURL`); Rust loads it. For such a document the Go recorder gives the
    writer a loader of `data:` URLs only, writes the log line of a missing loader for the
    other images, and logs the rule (`portDocxWrite`); the output is compared in full (16
    cases, 48 outputs).
  - `xml-chars`: as in the DOCX package writer, Go writes characters that XML 1.0 does not
    allow into the parts of a DOCX, XLSX or PPTX package. Rust drops them; the rule removes
    them from the DOCX, XLSX and PPTX lines of the Go transcript.
  - `xlsx-non-finite`: Go writes the text `NaN`, `+Inf` and `-Inf` as number cells, which Excel
    cannot read. Rust writes them as text.
  - `xlsx-overlap`: a later span can take slots of an earlier span; Go then writes merged
    ranges that overlap, and Excel does not open the workbook. Rust writes the range of a cell
    only when the cell has all the slots of its rectangle; the rule removes from the Go
    transcript each range that overlaps a later range.
  - `fixed/xlsx-sheet-names`: Go cuts a sheet name at 31 bytes, which can split a character
    (the workbook then has text that is not UTF-8), and keeps an apostrophe at an end and
    control characters, which Excel does not accept. Rust cuts at 31 UTF-16 units (the Excel
    limit) and removes them.
  - `pptx-cell-image`: Go makes the runs of a table cell when it writes the slide; the
    picture of an image in a cell is queued and never written, and its media part has no
    reference. Rust writes the picture after the table. The PPTX output of a document with an
    image in a table is not compared (20 outputs); `fixed/cell-image-export` has the Rust
    result.
  - `pptx-overlap`: as for XLSX, Go writes merge cells that overlap when a later span takes
    slots of an earlier span. Rust gives the spans only to a cell that has all the slots of
    its spans, and writes its other slots as empty cells. Not compared (8 outputs);
    `fixed/span-overlap` has the Rust result.
  - `pptx-cell-blocks`: Go writes the text of a table cell as one paragraph, with nothing
    between its blocks ("b" and "c" become "bc"). Rust writes a paragraph for each block with
    inline content, as the DOCX writer does. Not compared (16 outputs);
    `fixed/pptx-cell-blocks` has the Rust result.
  - `fixed/huge-image-size`: Go multiplies the pixel size of an image by 9525 EMU with int64
    wrap and writes a negative extent. Rust saturates.
- Other rules of `tests/write.rs`: `image-decode-text`: the log line of an image that cannot be
  decoded has the error text of the Rust decoders; the line is compared up to that text (2
  outputs). A transcoded PNG has the same pixels and not the same bytes in Go and Rust, so both
  recorders write each `\pict` as "png WxH HASH" of its 8-bit RGBA pixels or "jpeg HASH" of
  its bytes.

Go `TestRecordWriters` (`pkg/omnidoc/portwrite_test.go`) opens documents of each format but PDF
with bundled fonts (64 crafted HTML documents, a DOCX of list markers, the HTML and Markdown
files of the repository, and the DOCX, RTF, XLSX, XLS, EPUB and PPTX cases of the frontend
recorders without their `fixed/` cases; Go opens a DOCX with the explicit form of a bare
`<w:vMerge/>`, as in the DOCX recorder). It records the output and the log lines of each
writer: CSV, TSV, Markdown, Markdown cut at 60 bytes, plain text, HTML, an HTML fragment, and
an HTML fragment and Markdown with an image directory (with the name, size and hash of each
file), RTF with three page settings (pictures as above), and DOCX with three page settings
(the parts of the package, a PNG as its pixels, other media as length and hash; the `fixed/`
transcripts show the document body and the media only), XLSX (the parts; the `fixed/`
transcripts show the sheet list and the sheet data only), and PPTX with four slide sizes (the
default, 300.03 x 60.5, and one side 0 for each side; the `fixed/` transcripts show the shape
tree of each slide and the media), and EPUB with and without a title (the parts, and the method
of a first `mimetype` entry; the `fixed/` transcripts show the list of the table of contents and
the body of each chapter). A case named `dir/PATH` is opened
with the loader of its directory in `testdata` (the `htmldoc` page, and a page of JPEG, HEIC,
WebP, PNG and GIF images with sizes and missing files). `tests/write.rs`: **284 cases (98 with
CSV output, 7 fixed, 26 XML error texts by rule), 0 differ**.

Mutations: CSV 28, 26 detected; the 2 others are equivalent for CSV (no box has a block kind and
`display: inline`; a replaced box that is not an image has no children and no alt text).
Markdown 58, 55 detected; the 3 others: the cache of exported images (the same file is written
again with the same name), the `/` trimmed from `image_ref` (`path.join` removes it), and a
marker of only `.` or `)` (no input gives one: string `list-style-type` is not supported).
HTML 39, 37 detected; the 2 others cannot occur in this writer: an empty `src` from the image
hook (only the EPUB writer gives one) and a list with no item (a list container has one).
RTF and image conversion 51, 46 detected; the 5 others cannot occur: a list item outside a list
(its parent is a list container, see the defects list), a heading in a quote with no tag, a
replaced box that is not an image (the walk calls the image hook only for `img`), an image of
size 0 that its decoder accepts, and `\r` or form feed in a run (box generation removes them).
DOCX 52, 48 detected; the 4 others: a list item outside a list and a heading in a quote with no
tag (as for RTF), the link that opens again after an image in it (the next run of the link opens
it in any case), and the check for an empty line of a code block (an empty run, which the
package writer drops).
XLSX 34, 34 detected. PPTX 59, 57 detected; the 2 others are equivalent: the `\n` trimmed from
the end of a code block (an empty line is skipped in any case), and `emu` with `round` (the
values are not negative). EPUB 24, 21 detected; the 3 others cannot occur: an `h6` that is not
taken whole (it has inline content, so the last test takes it), a list item outside a list (its
parent is a list container), and an inline box with inline content at block level (box
generation puts it in an anonymous block).

## SVG writer

`crates/omnidoc/src/svgwrite.rs`: `SvgDevice` writes each `Device` call as SVG markup: paths, clips as nested
`<g clip-path>`, groups with opacity, blend mode and masks, native linear and radial gradients,
glyphs as `<use>` of one outline definition with an `aria-label`. A mask, offscreen content and a
shading with no SVG form (a mesh, a focal radius) are drawn by the raster backend and embedded as
PNG. `Document::write_svg` paints a PDF page (`omnidoc_raster::run_page`) or a reflow page
(`paint_page`) on it; a panic while painting is an error, and the page is not written.

Differences from Go (named rules in `tests/svgwrite.rs`):

- `svg-glyph-dedup`: one definition for each distinct outline. Go keys the definitions on the
  face object and writes an outline again for each face object. A Rust face is a borrow, and its
  address can be used again by another face, so the address is not a key.
- `svg-attr-quote`: Go writes `aria-label` with Go string escapes (`%q`), which XML does not
  read (`\\`, `\x01`). Rust escapes it for XML only; with `xml-chars`, characters that XML does
  not allow are dropped.
- `svg-empty-mask`: a mask that covers no area hides its group. Go writes the group with no
  mask, so the content of a `clipPath` with no valid child shows.
- `svg-canvas-roundtrip`: Go keeps the canvas colour premultiplied in 8 bits and divides it again
  in `rgbaOf`: `rgba(255,0,0,.5)` is written `#fd0000`. Rust writes the straight colour.
- An unknown blend mode is not possible in Rust (`BlendMode` is parsed at the boundary), so the
  Go log "blend mode has no CSS equivalent" does not occur.
- A sampled shading above 2^27 pixels is skipped with a log line (the cap of the raster backend);
  Go has no cap.

`tests/svgwrite.rs` against `TestRecordSVGWrite` (`pkg/omnidoc/portsvg_test.go`): the pages of 971
documents (5 crafted HTML documents for the canvas, escapes, CSS paint and SVG paint; the
`htmldoc` page; 867 resvg SVG files; 8 external PDFs and 90 recorded PDF fixtures), the first
two pages of each, with default options and with scale 1.5, a background and a title: **1962
runs, 0 differ** (rules: `svg-empty-mask` 16, `svg-attr-quote` 2, `svg-canvas-roundtrip` 2,
`svg-glyph-dedup` 2, "fused multiply-add" 1). The SVG text is compared with ids numbered again
and glyphs by their path data, numbers to 0.002; embedded images by their pixels with the
contract tolerances (premultiplied, 1 % of the pixels by more than 4; luma for a document with
JPEG data); masks by coverage over the union of the two rectangles (Go crops a clip mask to the
shapes, the Rust raster backend gives the page). 6 runs at scale 1 are above 1 % at the edges of
shapes only (`EDGES`; each passes at scale 1.5). The "fused multiply-add" run: Go computes the
determinant of `ScaleFactor` as `fma(-b, c, a*d)` = 9.000000000000002, so a filter region bound
is 156.00000000000003 and the buffer has one more row (checked with `math.fma`).

Mutations: `SvgDevice` 45, 44 detected (unit tests in `crates/omnidoc/src/svgwrite.rs` for the branches that
the documents do not reach: an unbalanced group, a near-singular shading, a focal radius, an
empty soft mask, a mask with an offset, label trimming); the other is equivalent (a shading in an
empty clip paints nothing on the native and on the sampled path). `write_svg` 6, 5 detected; the
other cannot occur (the page index is checked before the paint).

## PDF writer

`crates/pdfwrite`: the laid-out pages as a PDF with selectable text. Each page is painted by the
reflow painter (`paint_page`) into `PageDevice`, a `Device` that writes content-stream
operators: glyphs as text in embedded fonts (a Type 1 face as a simple font with codes in the
order of first use, at most 256; a TrueType face as Type0/Identity-H with a subset `FontFile2`;
an OpenType CFF face as `FontFile3 /OpenType`), paths, clips, groups as transparency forms, soft
masks as native `/SMask` forms, linear and radial gradients as type 2 and 3 shadings with
stitching functions (an alpha gradient with a DeviceGray soft mask), and images as RGB with a
DeviceGray `/SMask`. A shading with no native form (a repeating gradient, a conic gradient) is
sampled into an image at 1 pixel for each point; a CSS or SVG filter paints unfiltered (logged).
When `page_height_pt` is set, a taller layout page is cut into bands between items (Go
`straddleSafeCut`). The glyph codes are given in document order before the pages are painted
(on `workers` threads), so the output does not change with the number of threads.

Differences from Go (named rules in `tests/pdfwrite.rs`; each is a Go defect):

- `pdf-image-straight`: Go writes premultiplied colours under the `/SMask` (a pixel that is not
  opaque is too dark). Rust writes straight colours.
- `pdf-shading-flip`: Go places a sampled shading and a raster mask upside down. Rust places
  them upright.
- `pdf-text-alpha`: Go paints text opaque and with no blend mode.
- `pdf-group-alpha-shading`: in a group, Go puts the soft-mask form of an alpha gradient in the
  resources of the enclosing content, so the `gs` does not find it and the gradient is opaque.
- `pdf-mask-alpha`: Go writes `/S /Luminosity` for an alpha mask too. Rust writes `/S /Alpha`.
- `pdf-form-fonts`: Go gives a form no `/Font`, so text in a group or a mask has no font.
- `pdf-blank-page`: Go leaves out a band with no content (an empty buffer is a failed page), and
  a blank document is a PDF with no pages, which a reader rejects. Rust writes the blank page.
- `pdf-band-clip`: Go paints each item of a cut page on each band, and only the media box clips:
  the items next to a cut show again in the margins of the page before and after it, and the
  output grows with the bands times the items (`testdata/htmldoc` at a page height of 200 points:
  190 bands, 29291 images, 231 MB; `FEATURES.md` at 100 points: 11.7 GB of memory, 418 MB).
  Rust clips each band to its content area and paints only the items that can touch it
  (`FEATURES.md` at 100 points: 2.2 MB, peak 169 MB).
- `pdf-font-model` (no case in the corpus; unit tests): Go writes an OpenType CFF face as
  TrueType, which a reader cannot use; a bare CFF table, a face with no outlines that a PDF can
  hold, or a PFB that does not decode becomes outlines; a TrueType collection is embedded as its
  first face.
- `pdf-empty-clip` (unit test): Go writes no clip for an empty path, and the content shows.
- `pdf-balance` (unit test): Go writes a `Q` with no `q`, leaves a `q` open, and drops the
  content of a group that is not closed.
- `pdf-empty-image`: Go draws a reference to an image that it cannot write.
- `pdf-text-runs` (after the port; unit and integration tests): Go writes each glyph in a text
  object of its own (`BT`, `Tf`, `Tm`, `Tj`, `ET`). Rust writes the glyphs that follow one
  another with the same state in one text object, with a `TJ` array for each baseline and a
  `Ts` for a glyph less than one em off the baseline; each glyph is at its laid-out origin to
  the same precision.
- `pdf-actual-text` (after the port; unit and integration tests): Go maps each glyph code to
  the characters of its first use only, so a glyph that several letters share (the Naskh face
  draws `ب`, `ن` and `ي` on one tooth, with their dots as glyphs of their own) gives the wrong
  letter or U+FFFD, and Arabic extracts garbled. Rust writes each glyph of a cluster whose
  codes do not give its characters as a `/Span` with an `/ActualText`: the widest glyph has the
  characters, the others an empty text.
- Memory: a clip mask holds only its rectangle (Go fills a coverage mask that is not read); a
  sampled shading or raster mask above 2^27 pixels is skipped with a log line.

`tests/pdfwrite.rs` against `TestRecordPDFWrite` (`pkg/omnidoc/portpdf_test.go`): 1163
documents (5 crafted documents for the parts that the files do not reach: text alpha, tall
items, an alpha gradient in a group with an alpha mask, more than 256 glyphs of one face, an
empty document; the documents of the structure-writer recorder; the SVG writer documents), each
with the default options, with a 300 × 200 page, a 20-point margin and a title with escapes, and
with a 100-point page and no margin (the resvg files and `htmldoc` with the default options
only): **1743 runs, 0 differ** (rules: `pdf-band-clip` 254, `pdf-blank-page` 42,
`pdf-image-straight` 20, `pdf-shading-flip` 19, `pdf-group-alpha-shading` 7, `pdf-mask-alpha` 7,
`pdf-text-alpha` 5, `pdf-form-fonts` 2). Both files are parsed with `omnidoc_pdf`; the test
compares the title, the pages and media boxes, the content operators one by one (numbers to
0.002), the resources that an operator names (fonts with their programs and maps, images by
their pixels, forms with their content, shadings, graphics states) and the log lines. For
`pdf-band-clip`, Go is compared by operators with the Rust output of a test hook
(`omnidoc::differential::write_pdf_all_items`: no clip, each item), and that output with the
normal output by the pixels of the content area of each band (rendered at 72 DPI, equal). 6 runs
are not recorded: Go is stopped before a page that it would cut into more than 40 bands
(`README.md`, `CHANGELOG.md`, `docs/BACKLOG.md` and `docs/REQUEST-tinycld-calc-xlsx.md` at
100 points, `xlsx/google-export.xlsx` at both pinned heights), because each takes gigabytes in Go;
Rust writes them, and the test checks that it does. `FEATURES.md` runs with the default options
only.

Mutations: 46 in `device.rs`, `page.rs` and `shading.rs`, 46 detected. 14 were first missed by
the documents and are detected by unit tests in `crates/pdfwrite`: 6 of them give the Go
behaviour that a rule accepts (opaque text, an upright raster placement, `/S /Luminosity`, no
empty clip, an opaque image alpha, a blank page of Letter height), so only a unit test can see
them; the others are branches that no document reaches (the log of the first sampled shading
only, a dash pattern of zeros, a near-singular shading, a raster mask, an even-odd clip, a
filter).

## PDF structure extraction

`crates/omnidoc/src/extract/` (Go `pkg/internal/extract`): the structure of a PDF as a box tree
for the structure writers. The first writer that asks for the tree of a PDF document makes it
(`Renderer::Pdf { root }`, a `OnceLock`, Go `extractOnce`), with the log function of the open
options. Each page runs through the content interpreter with a device that paints nothing
(`NullDevice`: it keeps the images and the box of the clip) and with the text and graphics sinks.
The resources are the raster `PageResources` with the log prefix "extract", with no shadings,
patterns, graphics states or color spaces (Go `pageResources`). Then: glyphs to words and lines
(`words.rs`), right-to-left words to reading order (`bidi.rs`), one table for each page by the
lattice (ruling lines) or the stream (whitespace columns) strategy (`tables.rs`), reading order by
XY-cut and the kind of each block (`blocks.rs`), and the images, cropped to their clip and made
upright, as `<img>` elements with `data:` URIs (PNG, or JPEG of quality 90 if less than half the
size; `images.rs`). The writers load these images with `DataUriLoader` (Go `dataURILoader`).
`unicode.IsLetter` and `unicode.IsDigit` are `finl_unicode` categories; the JPEG encoder is
`image` (JPEG feature only).

Differences from Go (named rules in `tests/extract.rs`):

- `extract-line-grouping` (a Go defect): Go sorts the glyphs with a comparison that treats two
  baselines within the line tolerance as equal. That is not an order, so near lines are mixed
  (the heading of `testdata/htmldoc` over a line of smaller text gives "TA sinhgle deocumRent
  tehat..."). And a glyph joins a line only when its baseline is near enough for the size of the
  glyph before it, so a small glyph after a large one cuts the line (`run-props`: "ALLo" and
  "ffchanged..."). Rust sorts by baseline and then x, and a glyph joins the line when its baseline
  is within the tolerance of the largest size of the line. `Grouping::Go` (a port of Go
  `sort.SliceStable` and the Go tolerance) is a test hook
  (`omnidoc::differential::extract(.., go_lines)`): its result must be the same as Go for each
  document, and a document whose two Rust results differ counts under the rule.
- `extract-grid-limit` (memory): Go makes a table of any ruling grid and keeps a list for each of
  its cells. Rust refuses a grid of more than 100 000 cells (`MAX_LATTICE_CELLS`) with a log
  line, and makes no table (`raw/big-grid`: 329 × 329).
- Memory (no case in the corpus; unit tests): the images that the extraction of a document keeps
  have a budget of 512 MiB of RGBA pixels; an image past it is dropped, with one log line. An
  image made upright has at most 4096 × 4096 pixels (Go: 8192 × 8192).
- `deflate-text`: the text of a corrupt deflate stream (see the filter notes).
- `jpeg-decode`: an image of a PDF with JPEG data is compared by luma (`PARITY-CONTRACT.md`).

Go behaviour kept: one table for each page (the stream strategy looks at all the lines of the
page); a cell that a span covers keeps its text in the grid (the box is not written); a page
with `/Rotate` is read in the rotated frame, so text that the content does not turn reads down
the page. (Bold and italic, which Go never found: fixed, rule `extract-emphasis`.)

`tests/extract.rs` against `TestRecordExtract` (`pkg/omnidoc/portextract_test.go`): 340
documents (crafted raw PDFs for the parts that the files do not reach: a clip that hides or crops
an image, bad content, `/Rotate` 90, 180 and 270, a 329 × 329 ruling grid, an inline image; the
external PDFs; the PDFs of the content tests; crafted HTML written by Go `WritePDF` (lattice and
stream tables, columns, lists, right-to-left text, images); the documents of the structure-writer
recorder written by Go `WritePDF`): **340 documents, 0 differ** (rules: `plain-text` 82,
`extract-line-grouping` 8, `extract-grid-limit` 1, `deflate-text` 1, `jpeg-decode` 1). The test
compares the box tree line by line (kind, display, style, text, the attributes of a replaced
element; an image by its pixels: at most 1 % of the pixels differ by more than 4) and the log
lines in order. For the 326 documents that Go opens, it also compares the outputs of the
structure writers on the PDF (Markdown, plain text, an HTML fragment, CSV, the part names of the
DOCX) with their log lines, with each `data:` URI replaced by a mark; the plain text of a document
with a table or an image is not compared (the rule `plain-text` of the write test).

Mutations: 51 in `words.rs`, `bidi.rs`, `blocks.rs`, `tables.rs`, `collect.rs`, `images.rs` and
`lower.rs`, 51 detected. 10 were first missed by the documents and are detected by unit tests: a
non-ASCII left-to-right letter, a Roman marker with `l`, `c`, `d` or `m`, the cell of a word near
a column boundary, a gap between 1.5 and 3 font sizes, a word that crosses a boundary by 1 point,
a slanted segment, the second control point of a curve, a nested save of the clip, the JPEG size
rule, an image 2 points below the top of a block.

## Conversion entry points

`crates/omnidoc/src/convert.rs` (Go `convert.go`). `convert` and `convert_file` find the formats,
check the pair with `can_convert` before any layout, open the input with the conversion's options
(the caller's `open` options win: a log function that the caller did not set, bundled fonts, and
print media when `pdf.print` is set for a PDF output) and call `Document::write`, which checks the
pair again against the document's format and gives each writer its options with the conversion's
log function and bundled fonts. `convert_file` writes through a buffer and gives a flush error
only when the conversion succeeded (Go: the close error). The file errors have the Go text
(`open <path>: no such file or directory`, from the removed `omnidoc_gostd::os`); `Document::open` and
`open_html_file` use it too.

`tests/convert.rs` against `TestRecordConvert` (`pkg/omnidoc/portconvert_test.go`): `Convert` of 15
inputs (each input format, the PDF and DOCX made by the Go generators), each with its format and
with the format found from the content, and a byte string with no format, to 18 targets (each
format and `Unknown`); `ConvertFile` with the formats found from the paths and its errors (no
extension, a missing file, a missing output directory, the same format, an http(s) input, an HTML
file with an image next to it); an image or SVG page out of range, `Document.Write` to the same
format: **579 runs, 0 differ** (rules of `write.rs`: `docx-data-uri` 4, `plain-text` 2;
`transport-text` 1). Each run compares the error text, or the output (the text of a Markdown,
plain-text, CSV or TSV output; HTML with each `data:` URI replaced; else the detected format with
the part names of a ZIP or the size of an image), and the log lines.

Mutations: 19 in `convert.rs`, `with_convert_defaults` and `omnidoc_gostd::os`, 19 detected. 7 were
first missed and are detected by the cases above that were added for them and by unit tests (print
media for a PDF output only, the caller's log function first, the bundled fonts of an image
output).

## Crop and image output

`crates/omnidoc/src/crop.rs` (Go `pkg/crop`) and `crates/omnidoc/src/image_out.rs` (Go
`image_backend.go`). The crop rectangle is the largest window of the target aspect, placed at the
centre, against an edge, at a rectangle that the caller gives, or where the mean saliency score
(Sobel edges, saturation, a skin box, a centre prior) is highest. The window is resized with the
Catmull-Rom kernel of `x/image/draw`, with the same weights and the same order of the sums, so the
pixels are the same as Go's. Go makes the horizontal pass into a buffer of `dw` × `sh` pixels (32
bytes each); Rust adds each source row to the destination rows whose kernel range holds it and
keeps only the open rows (a unit test compares the two). The encoders are PNG (RGB if opaque, else
RGBA with straight alpha, as Go), JPEG (the premultiplied colours, as Go) and lossless WebP.

Differences from Go:

- Memory (not in Go): an output of more than 2^24 pixels (`crop::MAX_OUTPUT_PIXELS`) and a
  saliency crop of an image of more than 2^24 pixels (`MAX_SALIENCY_PIXELS`; the scores take 24
  bytes for each pixel) give `ErrorKind::TooLarge`. Go has no limit.
- The saliency scan: Go scores the rows on several threads, and on a tie between two windows
  other than the centred one keeps the one whose thread finishes first. Rust scans in order and
  keeps the first (no case in the recording has such a tie).
- `unsigned-size`: the sizes are `u32`, so a negative Go size is 0 in Rust and its error text
  has 0 (10 runs).
- `jpeg-encode`: another JPEG encoder. Compared decoded: luma mean difference 3 at most, or the
  Rust file is as near to the source as the Go file (a 3 × 1 image at quality 30: the sum of the
  channel errors is 66 for each pixel in Go, 31 in Rust).

`tests/image.rs` against `TestRecordImage` (`pkg/omnidoc/portimage_test.go`): 10 source images (6
synthetic: a gradient, a flat image with detail and a skin patch, transparency, 1 × 1, 3 × 1, a
straight-alpha image; the first page of 4 external PDFs at 24 DPI) × 15 crop option sets (each
strategy, an output larger than the source, 1 × 1000, saliency with weights off, a rectangle out
of the image, a size of 0), the same sources × 7 encode option sets (PNG, JPEG, JPEG quality 30,
WebP, a format that is not an image, WebP with a saliency crop, a bad crop), and `WriteImageRect`
on the 4 PDFs: **224 runs, 0 differ** (rules: `jpeg-encode` 17, `unsigned-size` 10). The crops
are compared by rectangle, error text and pixels (equal); PNG and WebP files decoded (equal
pixels, the same PNG colour type).

Mutations: 34 in `crop.rs` and `image_out.rs`, 32 detected. One was first missed and is detected
by a unit test (the summed-area mean). 2 are equivalent: `>=` for `>` in the window aspect (an
equal aspect gives the same window either way) and no skip of a weight of 0 (it adds 0).

## Command line

`crates/omnidoc-cli` (Go `cmd/omnidoc`), the binary `omnidoc`: `convert`, `rasterize`, `version`,
`help`. The flags of `convert` and `rasterize` are `clap` derive structs (`ConvertFlags`,
`RasterizeFlags`); the four commands are matched by hand, so that `-v` stays `version` and each
error has exit code 1. Phase 4 (2026-12-06) replaced the port of Go `flag` (`flag.rs`) with
`clap`. `clap` has no long flag with one dash, so `-name` is now an error with the hint
`--name`; see `CHANGELOG.md` 2.0.0 for the other syntax changes. `convert.rs` has Go `filepath.Rel` for the
links of `--images-dir`. The version comes from `OMNIDOC_VERSION`, `OMNIDOC_COMMIT` and
`OMNIDOC_DATE` at build time (Go: `-ldflags -X`).

Differences from Go:

- Memory (not in Go): Go renders all the pages of an image output before it writes them; Rust
  renders `--workers` pages at a time and writes them before the next.
- `usage-banner`: the first line of the usage is "omnidoc - pure-Rust document toolkit".
- `crop-size-strict` (Go defect not copied): Go splits `--crop-size` at each `x` and drops the
  empty parts, so "x20x30" and "20xx30" are 20 × 30. Rust takes exactly one separator.
- `output-pattern` (Go defect not copied): Go formats an output name with `fmt.Sprintf`, so
  "o-%d-%s.png" gives "o-1-%!s(MISSING).png"; Rust replaces each "%d" only.
- `transport-text`: an http(s) input whose host cannot be found (`example.invalid`). The error of
  the connection has the `ureq` text and no `Get "<url>": ` (see "HTTP loader"); the exit code and
  the text up to `fetch <url>: ` are the same.

Found by this test and fixed at the source:

- `crates/raster` `render_page`: a DPI of NaN fell back to 72 (Go keeps NaN and fails the size
  check), and the size errors wrote `inf` and `NaN` (Go `%g`: `+Inf`, `NaN`).
- `crates/layout-css` `decode_png`: the error of a short or wrong PNG has the Go `image/png`
  text ("EOF", "unexpected EOF", "png: invalid format: not a PNG file").

`tests/cli.rs` against `TestRecordCLI` (`cmd/omnidoc/portcli_test.go`, which builds the Go
command): 244 argument lists run in a directory of 21 input files (each subcommand and flag, the
flag syntax and its errors, each output format, page ranges, crops, `--images-dir` with relative
and absolute paths, `-v`, a file that cannot be created, a page that cannot be written). Each run
compares the exit code, stderr, stdout and each file written: equal bytes, or equal summaries
(the text; the HTML with the `data:` URIs masked; the part names of a ZIP; the page sizes and
`/Title` of a PDF) and, for an image and the first page of a PDF or SVG output, the pixels (mean
difference of the channels 1 or less, 3 for JPEG and small images; 16 or less in each tile of
32 × 32): **244 runs, 0 differ** (rules: `usage-banner` 6, `transport-text` 3,
`crop-size-strict` 2, `output-pattern` 1). The largest differences measured: 0.06 (page), 3.38
(tile).

Mutations: 102 in `crates/omnidoc-cli`, `decode_png` and `render_page`, 97 detected. 27 were
first missed; the cases added for them (print media, bundled fonts on a PDF input, margins with
a page height, the page sizes and the title of a PDF, a partial batch, `--from` that changes the
result) and unit tests (base prefixes, the usage layout, `Rel`) detect 22. 4 are equivalent: the
branch of `underscore_ok` for a character that is not a digit (only digits reach it), quotes on
the default of the list flag (it has no default), `Rel` for stdout (the writers clean the link,
so "./imgs" and "imgs" give the same text), and the number of pages rendered at a time (memory
only). 1 showed a defect: `--bundled-fonts` changed nothing for an HTML input, because the
system fonts were not found (fixed: see "System fonts for a document file").

## System fonts for a document file

Go defect not copied (rule `os-fonts-with-dir`, found 2026-12-05). Go `openReflowFrontend` and
`OpenHTMLFile` install `DirFontProvider` (the fonts in the directory of the document) as the
system font provider. That replaces the fonts of the operating system, so an HTML, Markdown,
DOCX or other reflow file never finds an installed family (`font: no face for "Menlo";
substituting bundled serif`), and `--bundled-fonts` has no effect. Rust
(`document.rs` `default_font_provider`) asks the directory fonts first, then the installed fonts
(`ChainFontProvider` in `crates/layout-font`); with `bundled_fonts`, the directory fonts only.
A provider that the caller gives is used as it is.

`tests/document.rs`: a file case whose transcript differs is opened again with the directory
fonts only (as Go) and must then be equal: 1 case (`showcase`, a page height that changes by
22.5 pt). `tests/os_fonts.rs`: a file finds an installed family and a font beside it; with
bundled fonts it finds the font beside it only. `ChainFontProvider` has a unit test. Mutations: 6,
6 detected.

## HTTP loader

`crates/resource/src/http.rs` (`HttpLoader`, `redact`), `proxy.rs` (Go `x/net/http/httpproxy`) and
`omnidoc_resource::url` (Go `net/url`: `Parse`, `ResolveReference`, `String`, `EscapedPath`, the
userinfo, the `url.Error` text, and `netip.ParseAddr` for IP literals). The client is `ureq` 2.12
with `rustls` (owner decision, 2026-12-05). Its own redirects and its proxy from the environment
are off: the loader follows the redirects itself (at most 10, each `Location` resolved by the Go
URL port), and the proxy of each request comes from the port of `httpproxy`. `Document::open_url`
(Go `OpenURL`) fetches the page and loads its resources with the same loader;
`Document::open`, `open_as` (HTML) and `convert_file` call it for an http(s) path.

Intended divergences:

- `redirect-auth-same-origin` (Go defect not copied): on a redirect, Go sends the
  `Authorization` header of the URL's user information to the same host name on another port.
  Rust sends it only to the same scheme, host and port (the default port included).
- `transport-url-dropped` (Go defect not copied): the text of an error of the Go client has
  `Get "<url>": `, with the query that `redact` hides. Rust does not repeat the URL.
- `transport-text`: an error of the connection (refused, no host, TLS) has the text of `ureq`.
  The text up to it (`fetch <url>: `) is the same.
- The roots of TLS are the Mozilla roots (`webpki-roots`), not the roots of the operating system:
  `rustls-native-certs` is not in the vendored crates. A server whose certificate is signed by a
  root that only the system trusts fails.
- A proxy must be an HTTP proxy: `ureq` 2 has no SOCKS5 or HTTPS proxy with `rustls`. The
  selection of the proxy (`NO_PROXY`, CGI) is the Go one.
- `NO_PROXY` compares a host name that is not ASCII as it is; Go converts it to IDNA first.
- The `Referer` of a redirect has no fragment (RFC 9110 10.1.3); Go sends the fragment. Not
  measured: the test servers do not read the header.
- The time limit is 30 s for each request, as Go `defaultRequestTimeout`; cancellation by a context is
  not ported (see "Cancellation").

`tests/http.rs` against `TestRecordHTTP` (`pkg/resource/porthttp_test.go`):

- 1331 pairs of a base and a reference: the parse, the resolved URL, `String`, each part of the
  URL and `redact` (IPv4 and IPv6 literals with zones and each `ParseAddr` error, escapes, ports,
  user information, opaque and relative forms, the RFC 3986 examples): **0 differ**.
- 288 proxy cases (`HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY` with domains, `*.`, IP addresses,
  CIDR, ports, a CGI process; loopback and `localhost`): **0 differ**.
- 74 loads against two local servers that serve the same routes as Go (statuses, each redirect
  code, relative, cross-port and broken `Location`, 10 and 11 redirects, user information, the
  size limit, gzip, chunked, a cut body, `data:` and other schemes): **0 differ** (rules:
  `transport-url-dropped` 5, `transport-text` 3, `redirect-auth-same-origin` 1).

`crates/omnidoc/tests/open_url.rs`: the error texts of `OpenURL`, a page whose image is fetched
relative to its URL, a 404 page (`ErrorKind::NotFound`). `tests/convert.rs` and
`omnidoc-cli/tests/cli.rs` now compare the http(s) cases (rule `transport-text`: the host
`example.invalid` cannot be found). Unit tests: `url` (RFC 3986 examples, errors, URLs that no
parse gives), `proxy`, `http` (base64, origin, redact).

Mutations: 73 in `url.rs`, `proxy.rs` and `http.rs`, and 1 in `Document::open_url`; all detected.
14 were first missed; the cases added for them: IPv4-in-IPv6 and zone literals, `~` and `?` in a
path, opaque `x:/a/b`, NO_PROXY CIDR prefixes over 32 and IP addresses with a port, and the unit
test of URLs that no parse gives. Removed as dead code: the socks5 default port, `PathUnescape`,
`PathEscape`, `QueryEscape` and their escape modes.

## Region rendering

Not ported (owner decision, 2026-12-01, confirmed 2026-12-05): Go `Document.RasterizePageRegion`,
`ErrRegionUnsupported`, `raster.NewRegion` and `WriteBounds`. The Go API goes at cut-over.

- The upnexty dashboard is the only caller. It calls it only when `fb.Bands > 1`; the default is
  1, and the strips caused a fault on the board (not examined).
- For more than one core, use the multi-thread mode of `vello_cpu` or strips in Rust, after a
  measurement on the armv7 board.

## Cancellation

Not ported (owner decision, 2026-12-05). The Rust API has no context, token or deadline.

- The Go library never cancels by itself. It only checks a `context.Context` that the caller
  gives. The one internal `WithCancel` is in the HEIF grid decoder: it stops the other tile
  workers after one tile fails. The Rust decoder does the tiles in series, so it does not need it.
- The Go library makes no internal timeout. The HTTP time limit is the client timeout (30 s,
  `defaultRequestTimeout`), and `HttpLoader` has it.
- The Go CLI always passes `context.Background()`. The only known caller that cancels is the
  upnexty dashboard (a 30 s timeout on open and raster); it will be written again in Rust.
- The Go checks are partial: no check in the PDF parse, the `@font-face` fetch
  (`context.Background()` in `layout/font/cache.go`), the margin-box running elements, or the
  paint of one page.
- Add a cancel token when a Rust caller needs it. The useful check points: between the children
  of a block in layout, between pages, and in the resource loader.

## DirLoader with a relative base

Go defect not copied (found on the armv7 board, 2026-12-05). Go `DirLoader` tests a relative
base as text. `filepath.Join(".", "fonts/a.ttf")` is `fonts/a.ttf`, which does not start with
`./`, so the base `.` (and the empty base) takes no reference. `Open("page.html")` in the working
directory thus gave a document with no fonts, images or style sheets, and no error: the page
used a fallback font (and on the host the layout took 921 ms in place of 5 ms, for the font
search). The base `..` takes `../../x`, which is outside it. The Rust loader makes a relative
base absolute (the working directory and the base) before the test.

- Recorder `pkg/resource/portdirloader_test.go` (`TestRecordDirLoader`): 4 working directories,
  16 bases (empty, `.`, relative, `..`, absolute), 28 references, on a small tree. Each case has
  the result for the base and for its absolute form. The recording is committed
  (`crates/resource/tests/data/dirloader-cases.bin`).
- Test `crates/resource/tests/dirloader.rs`: 1792 cases (273 loaded, 1405 not found, 114 other
  errors), 0 differences. Rule `dir-relative-base` (149 cases): for a relative base, Rust gives
  the Go result for the absolute form of the base. The text of an error other than "not found"
  is the OS text; only its class is compared.
- End to end: `omnidoc convert dashboard.html` (relative) and the absolute path give the same
  PNG; before the fix they did not, in Go and in Rust.
- Mutations: 11, all detected. 2 were first missed; the cases added for them: a sibling
  directory whose name starts with the base name (`../img2/z.png`), and `..\../../../a.css`
  (only the trim of `..\` brings it inside).

## Paint (items to Device calls)

`crates/layout-paint`: `paint_page` paints the items of a page on a `Device`: glyphs (outline,
colour layers with gradients, colour bitmaps), rules, borders of each style and rounded
borders, images with `object-fit`, background images and gradients in tiles, clips, transforms,
box shadows (sharp, or blurred on a surface) and CSS filters (on a surface, with the SVG filter
primitives). With this crate the HTML pipeline is complete from the document to the raster
backend, but for SVG content.

Go `TestRecordPaintOps` (in `pkg/omnidoc`, with the Device recorder) lays out and paints the
documents of the layout recorder (each fourth) and 47 documents for the paint code (border
styles, radii, shadows, filters, gradients, background images, object-fit, transforms, form
controls). The Rust test does the whole pipeline on a recording Device and compares the ops:
**161 documents, 166 pages, 2814 Device calls, 0 differences**, with a coordinate tolerance of
1e-6. An image that comes from a rasterized surface (a blurred shadow, a filter) is compared
with a mean difference of 1.0 at most; the largest that was measured is 0.5 (the two
rasterizers do not give the same edge pixels for text). Not compared: 3 documents with SVG
content, and the documents with two or more page margin boxes (Go paints them in the order of a
map iteration, so the op order of Go is not stable).

The test was checked with two changed constants (the dash length, the margin of the shadow
surface): each gives differences.

Design differences from Go:

- `Face` implements `render::GlyphFace`, so a glyph goes to `Device::draw_glyph` with its face.
- The region device (`WriteBounds`, Go `raster.NewRegion`) is not ported, so a blurred shadow
  has no check that its surface is in the region.
- `odr::Recorder` has an `offscreen` hook: the test renders a surface with the raster backend,
  as the Go recorder does with the Go rasterizer. The recorder writes straight alpha for a
  premultiplied image, as the Go recorder does.

## Follow-ups (after parity)

### Memory of large documents (measured 2026-12-04; follow-up after the port)

The table grid has a budget (owner decision, 2026-12-04; see the DOCX section). Measured with
`/usr/bin/time -l` on `tests/limits.rs` (release, macOS):

- The fixed cost was the system font list: `fontdb::Database::load_system_fonts` read each font
  file whole (about 640 MB of fonts on the test Mac), and each document made the list again. It
  is now `layout-font/src/scan.rs`: the same directories in the same order, with only the table
  directory and the `name`, `OS/2` and `post` tables read, and one list for each process. A
  document of one paragraph now peaks at 11 MB (was 431 MB). `scan::tests::same_list_as_fontdb`
  (ignored, run by hand) compares the list with `fontdb`'s, face by face: 980 faces, 0 differ.
  The generic families of the fontconfig configuration are not read, because they are not looked
  up. A table over 16 MiB, or a collection of more than 4096 faces, is read as absent.
- A document costs memory in proportion to its size: about 9 KB for each table cell and 13 KB for
  each table row (50000 short rows, about 1 MB of HTML, peak 1.1 GB). There is no limit on the
  input size or on the number of boxes.
- Follow-up (owner, 2026-12-04: after the port). Documents come from users, so the memory of one
  document must have a limit. Options to decide then: a cap on the input bytes for each format; a
  cap on the boxes (or the layout memory) of one document, with an error or a cut at the cap;
  smaller boxes (the cost for each cell and row above); an open that streams pages instead of a
  layout of the whole document. Measure on the armv7 board first.
- Done (2026-12-06): the PDF writer kept the content of all pages, and then the whole file, in
  memory before it wrote to `out` (as Go does). It now writes each page to `out` when it is
  painted (`pdfwrite/src/page.rs`, `render_and_write`); a painter does not start a page more
  than `2 * workers` pages ahead of the writer. The page content is compressed on the painter
  thread. The objects are in the order that they are written, not in id order (the page tree,
  id 1, is written last); each object is byte for byte the same. Measured (release, median of 3,
  M4 Pro): a 535-page document from 2.2 MB of generated HTML, letter pages, peak resident 1013
  MB before, 709 MB after (the open alone: 660 MB); time 16.6 s before, 14.1 s after. Evidence:
  for each of the 907 corpus inputs that write a PDF, all pages of the old and new PDF raster
  to the same pixels, and the files have the same length; for the 535-page file, each object
  by id and the trailer are the same.
- The PDF writer reads all the items of a layout page for each band of it: the glyph pass
  (`FontEmbedder::use_glyph` for each band) and `band_items`. A tall page cut into `n` bands
  costs `n` times its items (in the run above, the glyph pass alone takes seconds). Follow-up:
  read each page one time.

### Fixed after the port (2026-12-05)

Go defects that the port copied, then fixed. The tests are in
`crates/omnidoc/tests/writer_content.rs`, if the item names no other test.

- `writer-list-siblings`: `boxwalk.IsListContainer` is true for a block with one list item child,
  and the list writers skipped the other children (`<p>x</p><li>y</li>` lost "x"). Each writer
  now writes such a child as a block in its place. The items around it stay one list (one
  numbering in DOCX and RTF; in HTML a later part of an `<ol>` has `start`).
- `writer-cell-blocks`: the blocks of a table cell were only its direct children, so the blocks in
  a wrapper (`<td><p>one</p><div><p>two</p><p>three</p></div></td>`) were one block with nothing
  between them ("twothree") in the CSV, TSV, XLSX, Markdown, text, HTML, RTF and EPUB writers.
  `boxwalk::cell_blocks` finds the blocks through the wrappers, as the PPTX writer did (rule
  `pptx-cell-blocks`); all the cell writers use it.
- `writer-block-images`: an image at block level (`display: block`) next to blocks is not put in
  an anonymous block, and each writer went into it as into a wrapper; a replaced box has no
  children, so the image was dropped (12 of the 13 `<img>` of `testdata/htmldoc/index.html`).
  `boxwalk::is_paragraph` makes a replaced box a paragraph of its own in each writer.
- `writer-grid-budget-log`: `boxwalk.BuildOccupancyGrid` has no limit on the grid (one cell with
  large spans takes GBs). Rust keeps its budget of 2^22 slots (see "Structure writers"), and now
  logs the cells that it drops, one line for each table; before, the drop was silent. Test:
  `grid_budget_drop_is_logged` in `write/boxwalk.rs`.
- `docx-nested-list-block`: the DOCX lowering puts a nested list level in the box of its item, a
  paragraph with an inline formatting context, and the layout skipped it ("unexpected non-inline
  child in inline formatting context"): the nested items of
  `testdata/external/docx/ComplexNumberedLists.docx` were not drawn. Go has the same defect; it
  laid out a DOCX with no logger, so the loss was not seen. Box generation must not leave a block
  in an inline context (CSS 2.1 9.2.1.1; the HTML box tree is normalized by `anon::normalize`),
  so the fix is in the lowering: the inline content of the item goes in an anonymous block, with
  the hanging indent of the paragraph, and the item becomes a block formatting context. Test:
  `crates/omnidoc/tests/docx_lists.rs`. The space after the item paragraph now comes after its
  nested list (the CSS nesting), not between the item and the nested list as in Word.
- `raster-smask-straight`: the rasterizer divided the colours of an image with an `/SMask` by the
  mask alpha as if they were premultiplied (Go `straightRGBA`), and a value above 255 wrapped,
  so such an image was too bright, with speckles of wrong colour on its soft edges. ISO 32000-1
  11.6.5.3: the colours are straight; with `/Matte` the stored colour is `m + a(c − m)`, and the
  rasterizer now removes the matte (in RGB: exact for gray and RGB images, near for CMYK). Tests:
  `smask_colours_are_straight` and `smask_matte_is_removed` in `crates/raster/src/image.rs`.
  Snapshots: the soft edges of the images in `external/pdf/google-doc-document.pdf` and
  `external/pdf/cropped-rotated-scaled.pdf`.
- `raster-16bit`: a 16-bit image sample was its high byte divided by 65535, so a 16-bit image was
  almost black. A sample is now the full big-endian value over 65535 (ISO 32000-1 8.9.5.2), and
  `/Decode` maps 0..65535 to its range, as for the other depths. This also applies to a 16-bit
  `/SMask`. Test: `sixteen_bit_samples` in `crates/raster/src/image.rs`. No snapshot changes: no
  corpus file has a 16-bit image.
- `pdfwrite-smask-straight`: the PDF writer and the rasterizer did not agree on the colours under
  an `/SMask`: the writer wrote them straight (rule `pdf-image-straight`), and the rasterizer
  read them as premultiplied, so a PDF that Rust writes rendered back with the wrong colours
  (`[40, 160, 80, 128]` came back as `[80, 64, 159, 128]`). The writer was correct (straight RGB,
  the alpha in a DeviceGray `/SMask`, no `/Matte`); `raster-smask-straight` fixed the reader. Test:
  `crates/omnidoc/tests/pdf_image_roundtrip.rs` writes an HTML image with translucent pixels as
  a PDF, renders it back on a transparent background and compares the straight colour and the
  alpha (within 2).
- `css-rem`: `rem` was read as `em`, so it used the font size of the element. CSS Values 4
  §6.1.1: `rem` is the font size of the root element. The cascade replaces each `rem` dimension
  of a value (after `var()` substitution, not in a `url()`) with px from the root font size,
  which the style now carries (`root_font_size_pt`, inherited). On the root element, `font-size`
  in `rem` uses the initial font size, and the other properties use the root's own font size.
  Test: `rem_is_the_root_font_size` in `crates/css/src/cascade.rs`.
- `css-declaration-split`: a declaration list was split at each `;`, also in a `url(...)`, a
  string or a block, and comments were removed before the split, also in strings. The list is
  now split with the tokenizer, at a `;` that is not in a string, a function or a block (CSS
  Syntax 3 §5.4.5); a comment is removed only where it is a comment. This also applies to the
  `style` attribute of SVG. Test: `declarations_split_at_top_level_semicolons` in
  `crates/css/src/parse.rs`.
- `css-keyword-ascii-case`: keywords, units, function names, property names, `!important`,
  at-rule names, pseudo-classes and HTML hint values were compared with the Unicode simple
  folding of Go (`strings.EqualFold`, `strings.ToLower`), so `in\u{17F}et` was `inset` and
  `blac\u{212A}` was `black`. CSS keywords are ASCII case-insensitive (CSS Syntax 3 §2.1; CSS
  Values 4 §2.2); `eq_ignore_ascii_case` and `to_ascii_lowercase` now do it in `crates/css`
  and in the CSS values that `crates/layout-css` reads (filter lengths, `currentcolor`, margin
  box `element()` and `string()` names). `page: Auto` is now the keyword `auto` (it was the
  page name `auto`). Test: `keywords_are_ascii_case_insensitive` in `crates/css/src/apply.rs`.
- `css-number-grammar`: CSS numbers were read with Go `strconv.ParseFloat` and `strconv.Atoi`,
  so `1_000`, `0x1p3`, `inf` and `nan` were numbers, and the tokenizer read `1e3px` as 1 with
  the unit `e3px`, `+5px` as a delimiter and a dimension, and `1.2.3px` as one malformed
  number. `crates/css/src/number.rs` has the grammar of CSS Syntax 3 §4.3.12 (`[+-]? digits?
  (. digits)? ([eE] [+-]? digits)?`); the tokenizer, the colour and transform numbers,
  `flex-grow`/`flex-shrink`, the integers (`widows`, `orphans`, `line-clamp`, counters, An+B,
  the HTML hints), `@page` sizes and the filter lengths of `crates/layout-css` use it.
  `crates/css` no longer depends on `omnidoc-gostd`. Tests: `numbers_follow_the_css_grammar`
  in `crates/css/src/apply.rs`, `grammar` in `crates/css/src/number.rs`, `numbers` in
  `crates/css/src/token.rs`, `filter_lengths_use_the_css_number_grammar` in
  `crates/layout-css/src/engine.rs`.
- `css-position-keywords`: `object-position` took the first percentage as x also after a
  horizontal keyword (`right 25%` gave x = 25 %, y = 50 %), and `background-position` (also the
  `background` shorthand and the `at` of a radial gradient) accepted `top 5px` (x = 5px) and
  `left right` (x = 100 %). CSS Values 4 §9.1: of two components, the first is horizontal
  (`left`, `center`, `right` or a length) and the second vertical (`top`, `center`, `bottom` or
  a length); only two keywords can swap. `right 25%` is now x = 100 %, y = 25 %; `top 5px` and
  `left right` are invalid. The two properties share one parser. Tests: `positions_and_sizes`
  in `crates/css/src/background.rs`, `others` in `crates/css/src/apply.rs`.
- `css-background-slash`: in the `background` shorthand all the text after the first `/` was the
  size, so `url(a) top / cover fixed` was invalid; the position components could be anywhere
  in the layer (`top url(a) left`), and a component could be given two times (the last won).
  CSS Backgrounds 3 §3.10: `<bg-position> [ / <bg-size> ]?` is one run, the size directly
  after the `/`, and the other components (image, repeat, attachment, one or two boxes, the
  colour of the last layer) in any order, each one time. A `/` with no position before it is
  invalid. A transparent colour in a layer that is not the last now makes the value invalid
  too. Test: `backgrounds` in `crates/css/src/apply.rs`.
- `css-auto-fill-count`: the count of `repeat(auto-fill | auto-fit, …)` was found by adding one
  repetition at a time, and had no limit, so `repeat(auto-fill, 0.000000001px)` in a wide
  container looped about 10^15 times and then made as many tracks. The count is now
  ⌊(size + gap) / (sum of the tracks + tracks × gap)⌋, corrected by one step for rounding, and
  at most the limit of one `repeat()` (100 000 tracks). Test:
  `auto_repeat_count_is_arithmetic` in `crates/css/src/grid.rs`.
- `css-shorthand-invalid`: a shorthand ignored a component that it did not know, or set the
  longhands one by one and stopped at the first bad part, so `border: 1px bogus red` was a red
  1 px border with no style, and `grid-template: 30px / bogus` set the rows. CSS Values 4 §2.2: a
  value that does not match the grammar is invalid as a whole, and the declaration is ignored.
  `border` and `border-<side>`, `flex-flow`, `list-style`, `font`, `text-decoration`,
  `place-*`, `grid-template` and `grid` now parse the whole value first (each component one
  time) and set their longhands only if it is valid. Components that the grammar has but the
  style does not model (`small-caps`, a decoration colour, a list image) are valid. Test:
  `shorthands_with_an_unknown_component_are_invalid` in `crates/css/src/apply.rs`. The `flex`
  shorthand with three factors, or with two bases, is invalid too; a unitless zero after the two
  factors is the basis (`flex: 1 1 0`, CSS Flexbox 1 §7.2). Test: `flex` cases in `others`.
- `css-no-probe`: a declaration with `var()` was valid if it changed a probe style (the initial
  style with each field changed: text with a suffix, an integer with bits flipped, …). A value
  equal to the probe value was "not accepted", so `z-index: var(--z)` with `--z: 24415` was
  dropped, and `font-weight: var(--w)` with `bold` too (the probe was bold). Now
  `apply_declaration` returns whether the property accepts the value, and leaves the style as
  it was if not; the cascade asks it directly. The probe, the `Perturb` trait and the
  `go_struct!` and `go_enum!` macros (with the Go field names) are removed; the types use plain
  derives. Test: `custom_properties` in `crates/css/src/cascade.rs`.
- `css-var-invalid-later`: after a declaration with a `var()` that is invalid at computed-value
  time, the property was skipped until a later declaration with a valid `var()`, so
  `color: var(--invalid); color: red` was not red. CSS Variables 1 §3.1: the invalid declaration
  makes the property `unset` in its place in the cascade; the declarations before it do not
  apply, and each later one applies as usual. The cascade now keeps, for each property, the
  position of the last invalid declaration, and skips only the declarations up to it. Test:
  `custom_properties` in `crates/css/src/cascade.rs`.
- `css-font-size-relative`: `font-size` kept the declared number with no regard to its unit, so
  `2em` was 2 and `150%` was 150 (the layout resolves the `em` of the other properties with the
  font size, but nothing resolved the font size itself). CSS Fonts 4 §2.5: `em` and percentages
  in `font-size` are of the computed font size of the parent (on the root, of the initial font
  size), as are `larger` and `smaller` (ratio 1.2); a negative size is invalid. The keywords
  are now ASCII case-insensitive, and `xxx-large` (48) is added. `apply_declaration` takes the
  font size of the parent; in the `font` shorthand, `em` and percentages of the line height are
  of the size that the shorthand gives. In a page margin box, the base style is the parent.
  Test: `font_size_is_relative_to_the_parent` in `crates/css/src/cascade.rs`. No snapshot
  changes: no corpus file has a relative font size.
- `css-integer-clamp`: `z-index` and `order` read an integer with wrapping arithmetic, as Go did,
  so `99999999999999999999` was 7766279631452241919; the other integers (`widows`, `orphans`,
  `line-clamp`, counters, An+B, the HTML hints) were invalid out of the `i64` range. CSS Values
  4 §5.2: an integer out of the supported range is clamped to it. `parse_integer` now clamps to
  the `i64` range, and `z-index` and `order` use it. The arithmetic on those integers does not
  wrap either: a counter stays at the end of the range (`saturating_add`), `:nth-*()` computes
  p − b in i128, `<ol start>` − 1 and the `<font size>` level saturate. Tests:
  `integers_are_clamped` in `crates/css/src/apply.rs`, `grammar` in `crates/css/src/number.rs`,
  `an_plus_b` in `crates/css/src/selector.rs`, `legacy_values` in `crates/css/src/hints.rs`,
  `inheritance_and_hints` in `crates/css/src/cascade.rs`, `counters_do_not_wrap` in
  `crates/layout-css/src/counters.rs`. No snapshot changes.
- `css-custom-ident-case`: page names (`page`, `@page <name>`), `string-set` names (and the
  name in `string()`) and running element names (`running()`, `element()`) were lower-cased,
  as in Go, so `@page Chapter` matched `page: CHAPTER`, and `string(Title)` read the string
  `title`. CSS Values 4 §4.2: a custom ident is case-sensitive. The names now keep their case,
  and a page rule matches a page name only if it is equal. `page: auto` is still the keyword
  (ASCII case-insensitive). Tests: `keywords_are_ascii_case_insensitive` and `others` in
  `crates/css/src/apply.rs`, `page_rules` in `crates/css/src/page.rs`, `string_set` in
  `crates/css/src/stringset.rs`, `margin_content` in `crates/layout-css/src/marginbox.rs`. No
  snapshot changes.
- `css-font-keywords`: `font-weight` set bold for `bold`, `700`, `800` and `900` as written, and
  upright for each other value (`bolder`, `BOLD`, `bogus`); `font-style` set italic for
  `italic` and `oblique` as written, and upright for each other value. CSS Fonts 4 §2.2:
  `font-weight` is `normal | bold | bolder | lighter | <number [1,1000]>`; §2.4: `font-style`
  is `normal | italic | oblique <angle [-90deg,90deg]>?`; keywords are ASCII
  case-insensitive, and another value makes the declaration invalid. The style models the
  weights 400 and 700 only, so a weight above 500 is bold (the face that font matching, §5.2,
  selects among the two), `bolder` is bold and `lighter` is not (the table of relative
  weights for 400 and 700). `oblique 0deg` is upright. The `font` shorthand uses the same
  grammar (`oblique 20deg 600 12px serif` is valid). The comment of the HTML user agent sheet
  that said `bolder` and `smaller` do not parse is corrected. Test: `font_keywords` in
  `crates/css/src/apply.rs`. No snapshot changes: the corpus uses `bold` only.
- `css-escapes-url-token`: the tokenizer of Go had no escapes and no url token: `\201C` in a
  string was the text `\201C`, `r\65 d` was not `red`, `.\31 0px` (the class `10px`) matched
  nothing, a `\"` ended a string, and in an unquoted `url(...)` a `/*` was a comment and a
  quote started a string. CSS Syntax 3: the tokenizer now decodes escapes in idents, strings,
  hashes and units (§4.3.7: up to six hex digits and one white space, or one character; zero, a
  surrogate or a value above U+10FFFF is U+FFFD), reads `url(` with no quote as one url token
  (§4.3.6), a newline in a string as a bad string (§4.3.5) and a URL with a quote, a `(`, white
  space inside or a non-printable character as a bad URL (§4.3.14). A token has its decoded
  `value` beside its source `text`. The value grammars read text, so the parser stores a
  declaration value with each escape decoded where the tokens stay the same (an ident that
  needs an escape keeps one, so `\31 0px` stays the ident "10px", which is not a length), and an
  unquoted URL as a quoted one (`url(a;b.png)` is `url("a;b.png")`); a declaration with a bad
  string or a bad URL is dropped, as no property accepts one. Property names are decoded. The
  selector parser reads tokens (so names are decoded, and `:nth-child(2n + 1)` with white
  space is valid; Go split it at the spaces and dropped it), and so does the `@page` selector.
  `unquote`, `take_func` and the comma splitters are token-based, so a `,` or a `)` in a string
  does not split; the `content`, `string-set` and margin box `content` strings are decoded.
  Tests: `escapes_and_urls` in `crates/css/src/token.rs` and `crates/css/src/cascade.rs`,
  `escapes_and_urls_in_declarations` in `crates/css/src/parse.rs`, `splitting` and
  `functions` in `crates/css/src/util.rs`, `dropped_selectors` in `crates/css/src/selector.rs`,
  `page_rules` in `crates/css/src/page.rs`, `margin_content` in
  `crates/layout-css/src/marginbox.rs`. No snapshot changes: the corpus has no escape and no
  unquoted URL with such characters.
- `css-position-3-4`: a position of three or four components (`right 10px bottom 20px`) was
  invalid. CSS Values 4 §9.1: a `<position>` (`object-position`, the `at` of a radial
  gradient) of four components is two edges, each with its offset, in any order; CSS
  Backgrounds 3 §3.6: a `<bg-position>` (`background-position`, the position of the
  `background` shorthand) also has three components, where one edge has no offset (`left 10px
  top`) or one group is `center`. `BackgroundPos` has `x_from_end` and `y_from_end` for a
  length from the right or bottom edge; a percentage from those edges becomes the percentage
  from the other edge (`right 10%` is 90 %). The layout gives a background position as a
  fraction of the free space plus pixels (`right 10px` is 1 and −10 px; the
  `pos_*_is_pct` flags of `BackgroundImageItem` are removed), and a gradient centre from the
  end edge as the tile size less the offset. `object-position` still takes no lengths. Tests:
  `positions_and_sizes` in `crates/css/src/background.rs`, `radial` in
  `crates/css/src/gradient.rs`, `others` and `backgrounds` in `crates/css/src/apply.rs`,
  `offsets_from_the_end_edge` in `crates/layout-css/src/background.rs`. No snapshot changes:
  the corpus has no position of three or four components.
- `css-var-shorthand-unset`: the `unset` of an invalid `var()` (`css-var-invalid-later`) was by
  property name, so `padding: 10px; padding-top: var(--none)` kept the top padding, and
  `margin: var(--none)` did not unset an earlier `margin-top`. CSS Variables 1 §3.1 and Cascade
  5 §1.2: the invalid declaration makes each longhand of its property `unset` in its place. The
  cascade now applies the declarations in order, and at an invalid `var()` copies each longhand
  of the property from the style before the declarations (the inherited or initial value). The
  new `crates/css/src/longhand.rs` has the longhands of each property (aliases such as
  `word-wrap` are their longhand) and the fields of each longhand. Tests:
  `invalid_var_unsets_longhands` in `crates/css/src/cascade.rs`; `longhands_hold_each_field`
  in `crates/css/src/longhand.rs` applies a value of each property that the style models and
  checks that its longhands hold each field that it sets. No snapshot changes: the corpus has no
  invalid `var()`.
- `table-grid-budget-log`: the CSS table layout (`crates/layout-css/src/table.rs`,
  `TableGrid::build`) drops a cell that makes the grid larger than `MAX_GRID_SLOTS` slots or
  `MAX_GRID_COLS` columns, and the drop was silent. It now logs one line for the table with the
  count of dropped cells, as `writer-grid-budget-log` does for the writers. Test:
  `grid_budget_drops_cells` in `crates/layout-css/src/table.rs`. No snapshot changes: no table of
  the corpus is past the budget.
- `grid-auto-tracks-cycle`: each implicit grid track had the first size of `grid-auto-rows` /
  `grid-auto-columns` (Go meant to cycle, but its index read the length of the slice that it
  appended to, so it was always 0). CSS Grid 2 §7.6: the implicit tracks take the sizes of the
  list in turn, so `grid-auto-rows: 10px 20px` gives rows of 10, 20, 10, … px. The layout makes
  no implicit track before the explicit grid, so the backward cycle of the specification has no
  case. Test: `implicit_tracks_cycle_through_the_auto_list` in `crates/layout-css/src/grid.rs`.
  No snapshot changes: the corpus has no `grid-auto-*` list of two or more sizes.
- `grid-abspos-not-items`: a grid container placed its absolutely positioned children as grid
  items, so each took a cell and moved the items after it, and was laid out in its cell. CSS
  Grid 2 §9: such a child is not a grid item. `layout_grid` now gives it to the positioned
  context, as the flex layout does, and it is laid out after the flow in its containing block
  (the padding box of the nearest positioned ancestor, or the page for `fixed`). The grid area
  of §9.1 as a containing block (a child with grid lines) is not done: such a child uses the
  padding box of the grid, as with `auto` lines. Test: `grid_abspos_child_is_not_an_item` in
  `crates/layout-css/tests/layout.rs`. No snapshot changes: the corpus has no absolutely
  positioned child of a grid.
- `percent-height`: a percentage `height`, `min-height` and `max-height` was of the width of
  the containing block (Go passed the width as the basis). CSS 2.1 §10.5 and §10.7: it is of
  the height of the containing block; if that height depends on the content, `height` is `auto`,
  `min-height` 0 and `max-height` `none`. `Engine::cb_height` is the definite content height
  of the containing block of the flow that is laid out: a block gives its own (a length, a
  flex or grid override, or a percentage of a definite basis) to its children; an anonymous
  block passes the basis of its parent through; the containing block of an absolutely
  positioned box is definite; a grid item's basis is its grid area (`auto` while the tracks are
  sized); the initial containing block is the page area of a paged layout (CSS Paged Media 3
  §3.3), a margin box for a running element, and not definite in one page of the height of the
  content. A replaced box uses the same basis, and a flex or grid container with a percentage
  height of a definite basis is definite. Test:
  `percentage_height_is_of_the_containing_block_height` in `crates/layout-css/tests/layout.rs`.
  No snapshot changes: the corpus has no percentage height.
- `background-layer-values`: each background layer used the repeat, position, size, origin and
  clip of the box (the values of the first layer of the `background` shorthand, or of the
  longhand, which took one value only), so in `background: url(a) no-repeat, url(b) repeat-x`
  both layers were `no-repeat`. CSS Backgrounds 3 §2.2: each of these longhands is a comma
  list with one value for each layer, and a list shorter than the list of images repeats.
  `ComputedStyle::background_repeat`, `background_position`, `background_size`,
  `background_origin`, `background_clip` and `background_attach` are lists (`BgList`, an
  `Arc<[T]>`), the longhands parse comma lists, the shorthand sets the list of its layers, and
  `BackgroundLayer` holds the image only. The layout reads the values of layer `i` with
  `layer_value`. Tests: `backgrounds` in `crates/css/src/apply.rs`,
  `background_layers_use_their_own_values` in `crates/layout-css/tests/layout.rs`. No snapshot
  changes: the corpus has no background of two layers with different values.
- `inset-shadow-rounded`: a box with rounded corners painted no inset shadow (Go skipped it).
  CSS Backgrounds 3 §7.1: an inset shadow is in the padding box, clipped to it with its radii,
  and its shape has the radii of the padding box less the spread (§7.1.1). `ShadowItem` has
  the radii of the padding box (`radii`, boxed so that an item stays small); the paint clips
  to the rounded padding box and draws a rounded shape, sharp or blurred. Test:
  `rounded_box_paints_its_inset_shadow` in `crates/layout-css/tests/layout.rs` (rasterizes a
  sharp and a blurred inset shadow in a round box). No snapshot changes: no rounded box of the
  corpus has an inset shadow.
- `relative-offset-rules`: `translate_items`, which moves the items of a relatively positioned
  box by its offset (and the margin boxes by the bleed), did not move a rule (an underline, a
  line-through, the border of an inline box), and did not move the origin of a transform, so a
  `position: relative; left: 30px` paragraph had its underline 30 px to the left of its text,
  and a turned box turned about its old centre. CSS 2.1 §9.4.3: the box moves with its
  content. A rule now moves, and a transform matrix `m` becomes `T(d) · m · T(−d)`. Test:
  `relative_offset_moves_rules_and_transforms` in `crates/layout-css/tests/layout.rs`. No
  snapshot changes: the corpus has no relatively positioned box with a rule or a transform in
  its first pages.
- `caption-positioned`: the relatively positioned descendants of a table caption, which wait
  for a stacking context to paint them (`BlockResult::pending_positioned`), were dropped by the
  table layout, so they were not drawn. Two causes: the table layout did not take them from the
  caption (it does for a cell), and a caption was not a block formatting context, so its
  fragment would not paint a positioned list. CSS 2.1 §9.4.1: a table caption establishes a
  new block formatting context. `establishes_new_bfc` now includes `TableCaption`, and the
  caption fragment takes its positioned descendants, as a cell does. Test:
  `table_caption_keeps_positioned_descendants` in `crates/layout-css/tests/layout.rs`. No
  snapshot changes: the corpus has no caption with a positioned descendant, and no caption whose
  margins or floats a new formatting context changes.
- `anon-fragment-identity`: an anonymous box has the default style, and the default
  `css::Transform` was all zeros (the Go zero value), which is not the identity. Where the
  fragment of such a box is painted by `append_items` directly (an anonymous table cell, a
  block formatting context), a zero matrix was pushed and its content collapsed to a point: the
  content of `<div style="display:table"><div>…</div></div>` was not drawn.
  `Transform::default()` is now the identity, and `transformed` is "not the identity" (so
  `transform: scale(0)`, also all zeros, is a transform, with its stacking context, as CSS
  Transforms 1 §3 says). Test: `anonymous_fragment_has_the_identity_transform` in
  `crates/layout-css/tests/layout.rs`. No snapshot changes: no anonymous cell of the corpus is
  painted by `append_items`.
- `bidi-l2`: the visual order of a line (`omnidoc_inline::reorder`) was that of the Go library:
  runs where the direction of the level changes, each RTL run reversed, and the runs reversed
  for an RTL paragraph. For levels above 1 that is wrong: in "a א 12 ב" (LTR paragraph) the
  number is at level 2, and Go gave "a  א12ב " where UAX #9 gives "a ב 12 א". `reorder` now
  applies rule L2 (`BidiInfo::reorder_visual`: from the highest level to the lowest odd level,
  reverse each run at that level or higher) to the levels of rule L1
  (`reordered_levels_per_char`, which was correct already), and mirrors a glyph at an odd level
  (L4). Test: `number_in_rtl_text` in `crates/inline/src/bidi.rs` (levels 1 to 3, and the L1
  trailing white space of an RTL line). No snapshot changes: the corpus has no number or
  embedding in right-to-left text.
- `fragment-own-background`: the two parts of a block that a page break splits, and the copies
  of the root and the body for each page, shared the background layers of the box
  (`Rc<RefCell>`). Each part moved the shared layers to its page, so the layers were moved two
  times (a page margin displaced them), and the head painted the background of the whole box
  below its bottom. CSS Fragmentation 3 §5.4 (`box-decoration-break: slice`): the background of
  a split box is drawn as if the box were not split, and each part shows its slice. Now each
  copy owns its layers (with the origin of the whole box), and a layer is clipped to the border
  box of its part when it is painted. The glyph lists of a copy are shared until a move, which
  copies them (`Rc::make_mut`), so a move of one copy does not move the other. Test:
  `split_box_background_is_sliced` in `crates/layout-css/tests/layout.rs`. No snapshot changes:
  the corpus has no split box with a background image or gradient.
- `fragment-relative-split`: a relatively positioned block is in the positioned list of its
  stacking context, and a page break replaced it by two parts only in the list of its parent.
  The stacking context kept the whole fragment, so it was painted whole on the page of its top.
  Also both parts of a split stacking context kept its whole positioned list, so a positioned
  descendant was painted on both pages. CSS Fragmentation 3 §4.4: each part of a box is on its
  page. Now `split_any_block_for_page` records the parts of each split fragment
  (`Engine::split_parts`); the positioned list of the root is expanded to the parts
  (`positioned_leaves`), and the list of a split stacking context is given to its parts (a
  fragment in the subtree of a part goes to that part, another one to the part at its Y). Test:
  `split_relative_box_is_painted_in_parts` in `crates/layout-css/tests/layout.rs`. No snapshot
  changes: the corpus has no relatively positioned block that a page break splits.
- `paginate-root-children-once`: the copy of the root for each page shared the other children
  of the root than the body (a `head` made visible), so each page painted them and moved them
  again by its margin (page 2 had them one margin lower, and so on). Also the copies of the root
  and the body were moved to their page by their Y only, not with their own content (background
  layers, lines, clip). Now the other children of the root are on the first page only (they are
  before the body; the first page starts at their top), and each wrapper copy is moved with
  `Frags::translate`, so each fragment of a page moves one time. Test:
  `root_child_is_on_its_page_once` in `crates/layout-css/tests/layout.rs`. No snapshot changes:
  no corpus document has a visible child of the root other than the body.
- `svg-use-of-use`: Go marked the target of a `use` as open before it built it, so a `use` that
  names a `use` found its own mark and drew nothing (a false cycle). SVG 2 §5.6: a `use` is in
  error only on a circular reference, also through an ancestor (`<g id="g"><use
  href="#g"/></g>`). `usage::cyclic_uses` now finds the `use` elements on a cycle one time per
  document: the strongly connected components (Tarjan) of the graph of child edges and `use`
  to target edges. Such a `use` draws nothing; a `use` that names content with a cycle in it
  draws that content without the `use` in error. The depth and node limits stay. Tests:
  `use_of_use_draws_its_target` and `use_on_a_cycle_draws_nothing` in `crates/svg/src/scene/mod.rs`.
  Snapshots: `structure/use/indirect.svg` (three bars, was two) and
  `structure/symbol/indirect-symbol-reference.svg` (the symbol is drawn, was empty);
  `structure/use/indirect-recursive-2.svg` and `-3.svg` (the `use` of an ancestor is in error,
  so one square, was two); `painting/marker/recursive-5.svg` (the end marker is drawn; its
  `use` found a false cycle before).
- `svg-stop-style`: Go read the stops of a gradient with the presentation attributes only, so a
  `style` attribute or a stylesheet rule on a `stop` had no effect, and `currentColor` and
  `inherit` read the `stop` only. SVG 2 §14.3: `stop-color` and `stop-opacity` are properties.
  The stops now take the cascade of the document (its sheets, no host, as other referenced
  content); `inherit` takes the value of the parent, and `currentColor` is the inherited
  `color` of the stop. Test: `stop_properties_use_the_cascade` in
  `crates/svg/src/scene/paint.rs`. No snapshot changes: the corpus has no stop with a `style`,
  a rule, or a value that its ancestors give.
- `svg-stop-opacity-multiply`: Go set the alpha of a stop to `stop-opacity`, so the alpha of
  `stop-color` was lost (`hsla(60, 100%, 50%, 0.5)` was opaque). SVG 2 §14.3: the stop colour
  is `stop-color` with its alpha multiplied by `stop-opacity`. Now the two multiply, with the
  rounding of `fill-opacity` (`compose_alpha`; Go truncated). Test:
  `stop_opacity_multiplies_the_alpha` in `crates/svg/src/scene/paint.rs`. Snapshots:
  `paint-servers/{linearGradient,radialGradient,stop}/hsla-color.svg` (the `hsla` stop is half
  transparent, was opaque); `stop-opacity/50percent.svg`,
  `linearGradient/single-stop-with-opacity-used-by-fill-and-stroke.svg` and
  `structure/use/complex-style-resolving-order.svg` change by 1 in a channel (the rounding).
- `svg-mask-inherit`: the content of a `mask` inherited from the ancestors of the `mask` element
  and skipped the element, so `<mask fill="white">` did not reach its shapes. CSS Masking 1
  §7.1 and SVG 2 §8.3: a `mask` is a container that is not drawn in place, so its content
  inherits from it and its ancestors (not from the element that uses the mask; that part was
  correct). Now the content inherits from the style of the `mask` element; the properties that
  are not inherited (`opacity`, `mask`) are dropped by `build_node`. `display` does not apply to
  a `mask` (CSS Masking 1 §7.1), so `display: none` on the mask or an ancestor does not hide
  the content any more. Test: `mask_content_inherits_from_the_mask` in
  `crates/svg/src/scene/mod.rs`. No snapshot changes: no corpus mask sets an inherited
  property on the `mask` element.
- `svg-percent-lengths`: Go resolved a percentage on a shape attribute against 0, with a log
  line, so `width="50%"` drew nothing. SVG 2 §8.9: a percentage is of the width of the viewport
  for `x`, `width`, `rx`, `cx`, `x1`, `x2`, of its height for the vertical ones, and of the
  normalized diagonal sqrt((w² + h²) / 2) for `r`. `shape_path` now takes the viewport; the
  log line is gone. In clip path, mask and pattern content with `objectBoundingBox` units the
  viewport is 1 by 1 (`BBOX_VIEWPORT`), so 50 % is half of the bounding box. Tests:
  `percentages_resolve_against_the_viewport` in `crates/svg/src/shapes.rs`,
  `percentages_in_bounding_box_units` in `crates/svg/src/scene/mod.rs`. No snapshot changes:
  the corpus has no percentage on a shape (the resvg files with one were not vendored; see
  `testdata/svg/resvg/README.md`).
- `svg-mask-url-space`: `parse_paint_server_ref` took the id from byte 4 of the value, so with
  white space before `url(` the id was wrong. The style values are trimmed first, but the
  cycle check of masks (`mask_ref_cycles`) reads the `mask` attribute of each `mask` as it is
  written: with `mask=" url(#m1)"` on `m2`, the chain `m1` → `m2` → `m1` was not found and
  `m1` was masked by `m2`. CSS Syntax 3: white space before a component value is not part of
  it. The function now skips CSS white space first. Test: `mask_url_with_white_space` in
  `crates/svg/src/scene/mod.rs`. No snapshot changes: no corpus value has white space before
  `url(`.
- `svg-font-weight`: `crates/svg` had its own `font-weight` parser (Go `style.go`): `bolder`
  and `lighter` added or took 100 (limited to 100..900), a weight of 600 or more was bold, the
  keywords were lower-cased with Unicode folding, and the `font` shorthand took no number
  weight (`font="600 12px serif"` read 600 as the size). CSS Fonts 4 §2.2: `font-weight` is
  normal | bold | bolder | lighter | <number [1,1000]>, with keywords in ASCII case;
  `bolder` and `lighter` follow the table of relative weights (`bolder` of 400 is 700, of 600
  is 900); with the faces 400 and 700, font matching (§5.2) selects bold above 500. The CSS
  crate now exports its parser as `font_weight(value, parent)` and `is_bold_weight` (rule
  `css-font-keywords` uses them, with no change of result), and the SVG style uses them; the
  weight is an `f64`. In the shorthand a number is the weight if a size follows it. Test:
  `font_weight_follows_css_fonts_4` in `crates/svg/src/style.rs`. Snapshot:
  `text/font-weight/bolder-without-parent.svg` (the `bolder` line is bold, was 500 and
  regular; the file compares it with a line of weight 700).
- `ascii85-overflow-error`: an ASCII85 group above `s8W-!` wrapped to 32 bits, as in Go, and was
  not an error. ISO 32000-1 7.4.3: such a group is an error. The group value now uses checked
  arithmetic, and an overflow is a `Malformed` error (the padded last group of valid data cannot
  overflow). Tests: `ascii85_largest_group` and `ascii85_overflow_is_an_error` in
  `crates/filter/tests/filter.rs`. No snapshot changes: no corpus stream has such a group.
- `predictor-params-error`: the predictor arithmetic on `Colors`, `BitsPerComponent` and
  `Columns` wrapped as Go `int`, an explicit 0 was read as "not specified", any `Predictor` other
  than 1 and 2 was PNG, and a bytes-per-pixel of 0 (negative `Colors`) made PNG "Sub" add each
  byte to itself. ISO 32000-1 Table 8: `Predictor` is 1, 2 or 10 to 15, `Colors` 1 or more,
  `BitsPerComponent` 1, 2, 4, 8 or 16, `Columns` 1 or more. With a predictor, another value, or
  a row size that overflows, is now a `Malformed` error; with no predictor the keys are not
  read. `omnidoc_filter::Params` holds the four keys as `Option<i64>` (absent is `None`). Tests:
  `predictor_defaults`, `predictor_params_out_of_range_are_errors` and
  `predictor_params_are_not_read_with_no_predictor` in `crates/filter/tests/filter.rs`;
  `filter_chain` now sets the keys as `Some`. No snapshot changes: the corpus predictors have
  valid parameters.
- `zlib-ignore-checksum`: a zlib stream with a wrong Adler-32, or with corrupt data, was decoded
  again from its first byte as raw deflate, as in Go, and was an error only if that failed also.
  Owner decision (2026-12-05): a bad checksum is accepted, as pdf.js and MuPDF do, in one decode.
  The data after a valid zlib header is now inflated one time and the trailer is not read; a
  corrupt stream is a `Malformed` error. A truncated stream still gives the bytes decoded so
  far. Tests: `zlib_bad_checksum_is_ignored` (was an error) and
  `zlib_corrupt_data_is_not_read_again_as_raw_deflate` (was decoded as "A") in
  `crates/filter/tests/filter.rs`. No snapshot changes: the corpus zlib streams are valid.
- `function-error-range`: a Type 4 program error gave zeros that were not clamped to `/Range`,
  with no log line. ISO 32000-1 7.10.5 defines no result for a program error, and each output
  of a Type 4 function is clamped to its range. The outputs are now zeros clamped to `/Range`,
  and the first error of each function is logged (a warning). Test:
  `program_error_gives_zeros_clamped_to_the_range` in `crates/raster/src/function/postscript.rs`. No
  snapshot changes: no corpus function has a program error.
- `function-not`: the Type 4 stack held only `f64`, booleans were 1 and 0, and `not` was logical
  for 0 and 1 and bitwise for other values, so `1 not` gave 0 (PostScript: -2). ISO 32000-1
  7.10.5.1: the language has integers, reals and booleans with the PostScript types. The stack
  now holds typed values: a number with no decimal point is an integer; `add`, `sub` and `mul`
  of two integers give an integer, or a real when it overflows; comparisons, `true` and `false`
  give booleans; `and`, `or`, `xor` and `not` are logical for booleans and bitwise for integers;
  `idiv`, `mod`, `bitshift`, `copy`, `index` and `roll` take integers; `if` and `ifelse` take a
  boolean; a boolean output is an error. An operand of the wrong type is a program error
  (`typecheck`). `cvi` out of the `i64` range is an error (was a saturation, NaN to 0), and
  `i64::MIN -1 idiv` gives the real 2^63 (was a Go wrap to `i64::MIN`). Tests:
  `not_is_logical_for_booleans_and_bitwise_for_integers`,
  `logic_operators_keep_the_operand_type`, `a_boolean_output_is_a_program_error` and the typed
  forms of the earlier tests (`integer_edges_do_not_panic` changed for `idiv`) in
  `crates/raster/src/function/postscript.rs`. No snapshot changes: the one corpus Type 4 program
  (`pdf-gen/shading-function.pdf`, `{ 0 exch }`) has no boolean.
- `postscript-number-syntax`: a Type 4 word was a number if Go `strconv.ParseFloat` accepted it
  (underscores between digits, hexadecimal floats, exponents, `inf`, `nan`), and each other word
  was an operator that failed only when it ran. ISO 32000-1 7.3.3 and 7.10.5.1: a number is an
  optional sign and digits with at most one decimal point; the operators are those of Table 42.
  A number now follows that syntax (an integer above the `i64` range is a real, PLRM 3.2.2), and
  a word that is neither a number nor an operator of Table 42 is a parse error of the function.
  Tests: `numbers_follow_the_pdf_syntax`, `an_unknown_word_is_a_parse_error` and
  `each_operator_is_known_to_the_interpreter` in `crates/raster/src/function/postscript.rs`;
  `program_error_gives_zeros_clamped_to_the_range` now fails with `add` on a short stack (its
  unknown word is now a parse error), and `integer_edges_do_not_panic` gives `cvi` a large
  integer, not `1e300`. No snapshot changes.
- `pdf-empty-kids`: an empty `/Kids` array counted as no array (a nil slice in Go), so a page
  tree node with `/Kids []`, no `/Type`, and `/Contents` or `/MediaBox` was a page. ISO 32000-1
  7.7.3.2: a node with `/Kids` is a page tree node, and its `/Kids` can be empty. A `/Kids`
  array of any length now makes such a node a page tree node; a node with a `/Type` is decided
  by its `/Type`, as before, and a node with no `/Type` and no `/Kids` but with content or a
  media box is still a page (a repair for producers that omit `/Type`, as pdf.js and MuPDF
  do). Test: `an_empty_kids_array_is_a_page_tree_node` in `crates/pdf/src/page.rs`. No
  snapshot changes: no corpus file has an empty `/Kids`.
- `pdf-null-decodeparms`: each stream read `/DP` when `/DecodeParms` was absent, and a null
  `/DecodeParms` hid `/DP`; an inline image with both kept the null. ISO 32000-1 Table 92: `/DP`
  is an abbreviation of inline images only; 7.3.9: a null value is the same as an absent key.
  The stream filters and the `/JBIG2Globals` lookup now read `/DecodeParms` only, and the inline
  image path (which writes the abbreviations out in full) drops null values first, so its `/DP`
  is read. Tests: `dp_is_not_a_stream_key` in `crates/pdf/src/resolve.rs` and
  `inline_image_null_decode_parms` in `crates/raster/src/image.rs`. No snapshot changes: no
  corpus stream has `/DP`.
- `raster-decode-smask-indexed`: the `/Decode` array of an `/SMask` image was not read, the
  `/Decode` of an Indexed image was ignored, and the `/Decode` of a gray JPEG (two numbers) was
  ignored because the JPEG path took only six. ISO 32000-1 8.9.5.2 and Table 90: each image,
  the soft mask also, maps its samples through `/Decode`; for an Indexed image the default is
  [0 2^bpc-1] and the result is rounded to an index (an index past the palette stays black). The
  soft mask (raw and DCT) and the Indexed path now read `/Decode`, and a gray JPEG takes one
  pair. Tests: `smask_decode_is_read`, `gray_jpeg_smask_decode_is_read` and
  `indexed_decode_is_read` in `crates/raster/src/image.rs`. No snapshot changes: no corpus
  soft mask or Indexed image has a `/Decode`.
- `type1-cmap-standard-names`: the Type 1 character map was `cmap[GlyphToRune(name)] = gid` for
  each glyph in order, as in Go: the last glyph won (`$` was `dollar.oldstyle` in the bundled
  TeX Gyre fonts) and each name with no character went to U+0000. Adobe Glyph List
  specification: a name with a suffix after a period is a variant of the glyph of its base
  name. A name with no suffix now wins over a variant, else the first glyph wins, and a name
  with no character is not mapped (code 0 of a bundled font with no `/Encoding` no longer
  shows `hyphendbl.alt`). Test: `type1_cmap_takes_the_standard_glyph_name` in
  `crates/font/src/program.rs`. No snapshot changes: the corpus text in the bundled Type 1 fonts
  is mapped by glyph name, not through this map.
- `sfnt-no-os2-metrics`: an SFNT with no OS/2 table (or an OS/2 version above 5) got the default
  metrics (0.8, 0.2, 0): the Go library dereferences a nil table and the Go caller recovers from
  the panic. Apple TrueType fonts and many embedded subsets have no OS/2 table. Such a font now
  takes the `hhea` ascender, descender and line gap over the `head` units per em, and a later
  OS/2 version is read with the fields of version 5. Test: `sfnt_with_no_os2_table_uses_hhea`
  in `crates/font/src/program.rs`. Snapshot: `htmldoc/index.html/p1.png`, the two rows of
  bitmap emoji (`NotoColorEmoji-CBDT.ttf` has no OS/2 table) are about 1 px lower, from the
  `hhea` ascent (in the tolerance of the corpus test; the file is written again).
- `content-text-softmask`: glyphs were painted with no soft mask (Go does not wrap the glyph
  paint calls), so text under an ExtGState `/SMask` was not masked. ISO 32000-1 11.6.5: the
  soft mask applies to each painting operation. A shown string that paints (render modes 0 to 2
  and 4 to 6, and at least one glyph with an outline) now runs in one soft-mask group, as a fill
  does; one group for each string renders the mask one time for each string, not for each
  glyph (glyphs of one string that overlap with partial alpha composite in the group first).
  Test: `text_under_soft_mask` in `crates/content/tests/resources.rs`. No snapshot changes (all
  snapshots written again are equal in bytes).
- `content-pattern-sink`: a fill with a pattern colour painted the shading and returned before
  the graphics sink, so the PDF structure extraction did not see the filled path (a shaded
  table cell or rule). A pattern fill is a fill of the path; it now goes to the sink as a
  `VectorKind::Fill`, as a colour fill does. Test: `pattern_fill_goes_to_the_graphics_sink` in
  `crates/content/tests/resources.rs`. No snapshot changes (all snapshots written again are
  equal in bytes).
- `no-go-int-wrap-pdf`: the PDF pipeline copied the wraparound of Go `int` and `uint32` in
  these places. Each now uses checked arithmetic, or the limit of the specification:
  - xref table and xref stream: an object number past `i64::MAX` is a malformed error (the
    document falls back to the rebuild). An xref stream `/W` width is 0 to 8 bytes (ISO 32000-1
    7.5.8.2); other widths are an error (before, a width above 8 kept the low 64 bits and a
    negative width was 0 bytes).
  - Object stream: `/First` plus an offset that overflows is out of the data (`null`).
  - LZW: `EarlyChange` other than 0 or 1 is an error (Table 8).
  - Simple font `/Differences` and `/Widths`, CID `/W`: a code or CID past `i64::MAX` is not
    mapped (before, it wrapped to negative CIDs).
  - ToUnicode `bfrange` with a string destination: the codes past U+FFFF in the last UTF-16
    unit are not mapped (before, they wrapped to U+0000 and up).
  - CBDT image ranges and COLR paint offsets: a sum past 32 bits is out of the table.
  - TrueType phantom points: the side-bearing sums are 32-bit, not 16-bit.
  - WOFF2 `glyf`: a first contour with no point is an error (its end point wrapped to 65535),
    and a coordinate sum past 32 bits is an error.
  - SFNT builder: a directory header field above 16 bits is 65535.
  Kept: RC4 (`crypt.rs`), the PNG and TIFF predictor byte sums (mod 256 by definition) and the
  SFNT table checksum. Tests: `xref_table_object_number_overflow_is_an_error`,
  `xref_stream_widths`, `xref_stream_object_number_overflow_is_an_error`,
  `offset_overflow_is_out_of_the_data`, `lzw_early_change_out_of_range_is_an_error`,
  `cid_widths_do_not_wrap`, `bfrange_does_not_wrap`, `first_contour_with_no_point`,
  `directory_header`. No snapshot changes (all snapshots written again are equal in bytes).
- `osfont-exact-family`: Go `sysfont` gave "Arial Unicode MS" for `Arial` on macOS, the family
  check rejected it, and Go fell back to a bundled face although Arial was installed. The Rust
  provider (`OsFontProvider` in `crates/layout-font/src/system.rs`) finds the family by its
  exact name in `fontdb` and never had the defect; the family check stays as a guard. Test:
  `arial_is_not_arial_unicode` in `system.rs` (each style of Arial gives a file that declares
  `Arial`; skipped where Arial is not installed). No snapshot changes (no corpus document asks
  the system fonts).
- `xls-formula-string`: the STRING record of a formula with a string result was lost when a
  record other than SHRFMLA, ARRAY or TABLE came between them (Go cleared the wait at each
  other record), so the cell was empty. A STRING has no cell address and holds the result of the
  formula before it ([MS-XLS] String); the wait now ends only at the next cell record
  (`record::CELLS`), and a STRING after another cell is not used. Tests: `formula_string_follows`,
  `formula_string_after_other_records`, `formula_string_after_a_cell` in
  `crates/xls/src/sheet.rs`. No snapshot changes (all snapshots written again are equal in
  bytes).
- `xls-codepage-encoding-rs`: the BIFF5 code pages copied Go `x/text`: Windows-1252 and the other
  single-byte code pages were generated tables with U+FFFD for the bytes that `x/text` does not
  map, and the CJK code pages rejected the private use characters of WHATWG, the 19 GBK pairs
  that GB18030-2022 changed (`GBK_2022`), and consumed other bytes after a bad sequence. Each
  code page that `encoding_rs` has now decodes through it as it is (the WHATWG Encoding
  Standard: `0x81` in Windows-1252 is U+0081, GBK `A6 D9` is U+FE10, `AA A1` is U+E000);
  `charmap.rs` keeps only the DOS code pages that `encoding_rs` does not have. Tests:
  `encoding_rs_code_pages`, `dos_code_pages` in `crates/xls/src/codepage.rs`. No snapshot changes
  (the corpus workbooks are BIFF8, whose strings are Unicode).
- `xlsx-pivot-ids`: the XLSX editor took the largest `cacheId` and `rId` number plus one with
  wrapping arithmetic, as Go `int` does, so after `i64::MAX` the new id was negative, and a
  `cacheId` past `u32::MAX` was written although `cacheId` is an `xsd:unsignedInt`. `next_free_id`
  (`crates/xlsx/src/edit/mod.rs`) now gives the id after the largest in `1..=limit` (`i64::MAX`
  for `rId`, `u32::MAX` for `cacheId`), or the smallest free id when that is past the limit;
  `register_pivot_cache` uses `next_rel_id` for its relationship. Tests:
  `next_rel_id_after_the_largest`, `next_rel_id_does_not_wrap` in `edit/mod.rs`,
  `cache_id_after_the_largest`, `cache_id_stays_an_unsigned_int` in `edit/pivots.rs`. No snapshot
  changes (all snapshots written again are equal in bytes).
- `xml-bom-not-text`: `omnidoc_xml::dom::Part::parse` kept a leading byte order mark as a text
  node before the XML declaration, as Go `encoding/xml` and `etree` do, so the XLSX editor had a
  text node in the prolog of the part and wrote it back. The mark is the encoding signature, not
  character data (XML 1.0 §4.3.3 and Appendix F); the parse now drops it, and a part that the
  editor writes again is UTF-8 with no mark. Test: `byte_order_mark_is_not_text` in
  `crates/xml/src/dom.rs`. No snapshot changes (all snapshots written again are equal in bytes).
- `extract-list-kind`: the PDF structure extraction put each run of list items in one list with
  the tag of its first marker, so `- a` then `1. b` was one `ul` and the numbered item lost its
  numbering in the writers. `group_list_items` (`crates/omnidoc/src/extract/lower.rs`) now starts
  a new list where the kind changes (a bullet, or a marker that ends in `.` or `)`). Tests:
  `page_shape`, `list_runs_are_split_by_other_blocks_and_by_list_kind` in `lower.rs`. No snapshot
  changes (all snapshots written again are equal in bytes).
- `extract-emphasis`: the glyph sinks of the content interpreter had no weight or slant, so the
  PDF structure extraction never found bold or italic text (Go `blockEmphasis` read flags that
  were always false). `GlyphSource::style` (`crates/content/src/font.rs`) gives the style of a
  font, and `TextGlyph` carries it. A PDF font is bold for a base font name with `bold`, the
  ForceBold flag or a `/FontWeight` of 600 or more, and italic for a name with `italic` or
  `oblique`, the Italic flag or an `/ItalicAngle` other than 0 (ISO 32000-1 9.8.2;
  `font_style` in `crates/font/src/pdf_font.rs`). A word is bold or italic when each of its
  glyphs is; a paragraph or a list item is a text box for each run of one style
  (`Block::runs`), so the writers mark it (`one **two three** four` in Markdown). Not covered:
  synthetic styles (fill-and-stroke text, a slanted text matrix), and the text of headings and
  table cells (one style for the box). Tests: `crates/omnidoc/tests/pdf_emphasis.rs` (raw PDFs
  built in the test), `runs_of_one_style` in `crates/omnidoc/src/extract/blocks.rs`. No snapshot
  changes (all snapshots written again are equal in bytes; the bold text of the corpus PDFs is in
  headings and table cells).
- `pptx-xfrm-frame`: the PPTX reader took each element named `off` or `ext` in a shape as its
  frame, as Go did, so an extension list entry (`a:extLst/a:ext`, which has no `cx` or `cy`)
  after the transform set the size to 0. The frame is now the `a:off` and `a:ext` of the
  `xfrm` of the shape only (ECMA-376 Part 1 20.1.7.6; `RawShape::xfrm` in
  `crates/omnidoc/src/pptx.rs`). Test: `extension_list_is_not_the_frame` in `pptx.rs` (packages
  built in the test). No snapshot changes (the corpus has no PPTX).
- `pptx-field-text`: the PPTX reader dropped the text of a text field (`a:fld`: a slide number,
  a date), as Go did. A field holds a run with its value when the file was saved (ECMA-376
  Part 1 21.1.2.2.4); it is now a run with its properties and text. Test: `field_text_is_a_run`
  in `crates/omnidoc/src/pptx.rs`. No snapshot changes (the corpus has no PPTX).
- `pptx-line-break`: an `a:br` was a run with the text "\n", and the HTML writer wrote each run
  with that text as `<br>`, so a run whose text was a line feed (`<a:t>&#10;</a:t>`) was a break
  too. A break is the `a:br` element only (ECMA-376 Part 1 21.1.2.2.1): `Run::line_break` marks
  it, and a line feed in a run is text. Test: `only_a_break_element_is_a_line_break` in
  `crates/omnidoc/src/pptx.rs`. No snapshot changes (the corpus has no PPTX).
- `pptx-single-rels`: Go `firstRelOfType` took a relationship of a type from a map, so with two
  main parts, two layouts of a slide or two masters of a layout Go took either, and the port
  took the first in the part. A package has one main part, a slide one layout and a layout one
  master (ECMA-376 Part 1 13.3); two are now an error (`Rels::single_of_type`, the owner
  decision of 2026-12-05 to reject malformed input). Test:
  `two_relationships_of_a_single_type_are_an_error` in `crates/omnidoc/src/pptx.rs`. No snapshot
  changes (the corpus has no PPTX).
- `no-go-int-wrap-time`: the Go `time` port (now `crates/xlsx/src/time.rs`) copied the Go calendar code with the
  wraparound of Go `int`, so a far Excel serial gave a meaningless date, and Go `Sub` stopped at
  about 292 years, so `set_date` of a date after about 2191 wrote a wrong serial. The calendar
  is now the proleptic Gregorian calendar with `i128` arithmetic; `DateTime::new`, `add_days` and
  `add_seconds` give `None` out of the range of the type, and `sub` is exact. A serial is a date
  only from -9999-01-01 to 9999-12-31 (ECMA-376 Part 1 18.17.4.1): out of that range a cell with
  a date format is a number with General text (`numfmt::date_value`, `format_serial_date`), and
  `set_date` gives an error. Tests: `fields_out_of_range_move_on` and `far_times_do_not_wrap` in
  `time.rs`, `serial_out_of_the_date_range_is_a_number` in `crates/xlsx/src/numfmt.rs`,
  `date_serials` and `date_out_of_the_range_is_an_error` in `crates/xlsx/src/edit/sheet.rs`. No
  snapshot changes (the corpus has no date out of the range).
- `no-go-int-wrap-xlsx`: the XLSX reader and editor copied the wraparound of Go `int` and had no
  upper limit for a cell. A sheet has rows 1 to 1048576 and columns 1 to 16384, and `sheetId`
  and `numFmtId` are `xsd:unsignedInt` (ECMA-376 Part 1 18.2.19, 18.8.30). Now:
  `parse_cell_ref` rejects a cell past XFD or row 1048576 (Go wrapped a long column); a `row`
  or `col` element with a number out of the sheet is ignored (Go took `n - 1` of any number, and
  clamped a large `max`); a shared formula reference moved out of the sheet is `#REF!` (Go had
  no upper limit and wrapped); the editor gives an error for a cell, column, note or frozen
  pane out of the sheet (`check_cell`, `check_col`; `set_col_width`, `clear_col_width` and
  `set_frozen` now return `Result`, and a negative frozen count is an error); a new `sheetId`
  or custom `numFmtId` is the one after the largest valid id, else the first free id
  (`next_free_id`, now with a first id: 164 for a format). The column split, the cell after a
  frozen pane and the place of a note use plain arithmetic on the checked values. Tests:
  `references_out_of_the_sheet_are_bad` in `crates/xlsx/src/coords.rs`,
  `row_and_column_numbers_out_of_the_sheet_are_ignored` in `parse.rs`,
  `relative_references_move` and `references_moved_out_of_the_sheet_are_ref_errors` in
  `formula.rs`, `cells_out_of_the_sheet_are_errors` in `edit/sheet.rs`,
  `sheet_id_stays_an_unsigned_int` in `edit/mod.rs`, `custom_format_id_after_the_largest` and
  `custom_format_id_stays_an_unsigned_int` in `edit/styles.rs`. No snapshot changes.
- `no-go-int-wrap-css`: the last wrapping arithmetic of `crates/css`: `:left` and `:right`
  computed the page number `i + 1` with wrapping addition. They now test the parity of the index
  (`rem_euclid`), so no number is computed. No output changes (at `i64::MAX` the wrapped sum had
  the right parity). The CSS counters were done before (rule `css-integer-clamp`: they saturate).
  Test: `page_rules` in `crates/css/src/page.rs`. No snapshot changes.
- `css-unit-ascii-case`: `parse_length` in `crates/css/src/value.rs` matched the unit with
  case, so `1PX` and `2Em` were not lengths and the declaration was dropped. CSS Values 4 §2.2:
  units are ASCII case-insensitive; the unit and `auto` are now compared so. Test:
  `units_are_ascii_case_insensitive` in `crates/css/src/value.rs`. No snapshot changes; no WPT
  test changes.
- `css-id-hash`: each hash token with a name was an id selector, so `#123` matched
  `id="123"`. Selectors 4 §16: an id selector is a hash token of type "id", whose name starts an
  ident sequence (CSS Syntax 3 §4.3.9); `#123` and `#-1` now make the selector invalid, and
  `#\31 23` is the id `123`. Test: `id_selectors_need_an_id_hash` in
  `crates/css/src/selector.rs`. No snapshot changes; no WPT test changes.
- `legacy-font-size`: `<font size>` trimmed the value, took one sign and gave the rest to the
  integer parser, which takes a sign too, so `++1` was `+1` (size 4); and text after the digits
  made the value invalid. HTML "rules for parsing a legacy font size": leading ASCII white
  space, one optional sign, then ASCII digits (at least one); the text after the digits is
  ignored. `++1` and `+ 1` are now ignored, `+1x` is 4. Test: `legacy_values` in
  `crates/css/src/hints.rs`. No snapshot changes; no WPT test changes.
- `ua-small-big`: `ua.css` had no rules for `small` and `big`, so they did not change the font
  size. HTML §15.3.4: `small { font-size: smaller }`, `big { font-size: larger }` (ratio 1.2,
  rule `css-font-size-relative`). Test: `small_and_big_change_the_font_size` in
  `crates/layout-css/tests/layout.rs`. No snapshot changes; no WPT test changes.
- `css-rule-tokens`: the rule scanner of `crates/css/src/parse.rs` read bytes and counted
  braces, so a `{` or `}` in a string (`content: "}"`) ended or opened a block; and an at-rule
  with no block (`@import "a";`, `@charset "x";`, `@layer a, b;`) took the text up to the next
  block, so the next rule was lost. CSS Syntax 3 §5.4.1 to §5.4.3: the list of rules is read as
  tokens; a block is a `{}`, `()` or `[]` simple block, so a brace in a string, a comment, a
  function or brackets does not count; an at-rule ends at a `;` at its top level or at its
  block; and an at-keyword is `@` and an ident sequence (`@-1import` is a delimiter and a
  number, so it starts a qualified rule with a bad selector). The block text keeps its
  comments; the declaration parser removes them. Tests: `rules_are_read_as_tokens` and
  `sheets` in `crates/css/src/parse.rs`. No snapshot changes. WPT: 10 tests now pass. 5 tests
  passed before only by error and fail now; each needs a feature that is not there:
  `css-page/layers-003-print` and `layers-004-print` (cascade layers: `@layer a, b;` took the
  next `@page` rule with it, so the test and the reference had the same default margins);
  `CSS2/visudet/inline-block-baseline-010`, `-012`, `-014` (XHTML: the `<![CDATA[` of the style
  sheet is text in the HTML syntax, and its `[` opens a block that takes the whole sheet, as
  CSS Syntax 3 says; the old scanner dropped only the first rule).
- `css-em-computed-font-size`: `line-height` and `transform` resolved `em` (and the line height
  its percentage) with the font size at that point of the declaration order, so
  `line-height: 2em; font-size: 20px` used the old size; the line height of the `font`
  shorthand used the size of the shorthand also when a later `font-size` changed it. CSS Values
  4 §6.1.1: `em` is of the computed font size of the element. The declarations now keep `em`
  and percentages (a transform translation in `em` is in `Transform::em_x`/`em_y`), and
  `ComputedStyle::resolve_font_relative` resolves them after the declarations of the element
  (in the cascade and in a margin box), so a child inherits the computed length. Test:
  `em_is_of_the_final_font_size` in `crates/css/src/cascade.rs`. No snapshot changes; no WPT
  test changes.
- `css-object-position-lengths`: `object-position` kept only percentages (as two fractions), so
  a value with a length (`10px 2em`, `right 5px top`) was invalid. CSS Images 3 §5.6: it is a
  `<position>`. The style keeps it as a `BackgroundPos` (`object_position`); the layout
  resolves each axis as for a background position (a fraction of the free space and a length;
  an offset from the right or bottom edge is the free space less the length), and `ImageItem`
  has `pos_x_px` and `pos_y_px`. A length also moves an image with `object-fit: fill`. Tests:
  `others` in `crates/css/src/apply.rs`, `object_position_lengths` in
  `crates/layout-paint/src/lib.rs`. No snapshot changes; no WPT test changes (no test of the
  set has `object-position`).
- `css-grid-area-lines`: `grid-area: <name>` was an area name beside the four lines, and the
  layout used it before the lines, so `grid-area: main; grid-row: 1` ignored the `grid-row`;
  an unset of one line cleared the name. A named line (`grid-row: main`) was not resolved.
  CSS Grid 2 §8.4: `grid-area: main` sets the four lines to `main`, and a line that is not
  given copies the line it follows if that is a name (`main / 2` has the row end `main`);
  §8.3: the area gives the implicit lines `main-start` and `main-end`, which a start or end
  line `main` names. `GridPlacement::area_name` is removed; `area_lines` in
  `crates/layout-css/src/grid.rs` gives each named line of an area its line number. A name of
  no area is `auto`, as before: the lines of a track list have no names in this engine.
  Tests: `grid_area_name_is_four_lines` in `crates/layout-css/tests/layout.rs`, `track_lists`
  in `crates/css/src/grid.rs`. No snapshot changes; no WPT test changes.
- `css-font-weight-number`: the style kept the weight as a bool, and `bolder` and `lighter`
  were computed from 400, so `bolder` in a parent of weight 300 was bold (CSS Fonts 4 §2.2:
  400), and `lighter` in a parent of 900 was not bold (700). `ComputedStyle::font_weight` is
  now the computed weight (1 to 1000, inherited); `bolder` and `lighter` are of the weight of
  the parent (`ParentFont`, also in the `font` shorthand), not of an earlier declaration;
  `bold()` is a weight above 500, the face that font matching selects (§5.2). `ua.css` now
  has `b, strong { font-weight: bolder }` (HTML §15.3.3). Test: `font_weight_is_a_number` in
  `crates/css/src/cascade.rs`. No snapshot changes; no WPT test changes.
- `abs-cb-padding-box`: `resolve_absolute` used the content box of the positioned ancestor as
  the containing block, so offsets and percentages of an absolute box did not include the
  padding. CSS 2.1 §10.1: it is the padding box. Test: `absolute_box_uses_the_padding_box` in
  `crates/layout-css/tests/layout.rs`. No snapshot changes; no WPT test passes or fails from
  it (the pixel counts of 5 failing tests change).
- `rel-offset-percent-height`: a relative `top` or `bottom` percentage was of 0, also when the
  containing block height was definite. CSS 2.1 §9.3.2: it is of the containing block height,
  and it is `auto` when that height is not definite (then the other offset applies).
  `relative_offset` takes the definite height (`cb_height`) or `None`. Test:
  `relative_percentage_offset_uses_a_definite_height` in `crates/layout-css/tests/layout.rs`.
  No snapshot changes; no WPT test changes.
- `canvas-body-background`: `propagate_canvas_background` took the first block child of the
  root as the body, so a `head` with `display: block` gave the canvas its background. CSS
  Backgrounds 3 §2.11.2: the first `body` child of the root. `BoxNode::is_body` marks the box
  of a `body` element. Test: `canvas_takes_the_body_background` in
  `crates/layout-css/tests/layout.rs`. No snapshot changes; no WPT test changes.
- `flex-grid-definite-height`: the flex and grid layouts read the `height` of the container
  again as a raw length, so `box-sizing: border-box`, `min-height` and `max-height` did not
  change the height that the items fill. CSS Sizing 3 §4, CSS Flexbox 1 §9.8: the definite
  size is the content height after `box-sizing` and the min and max. Both now use
  `cb_height`, which `layout_block` sets from `resolve_fixed_height`. Test:
  `flex_and_grid_heights_use_box_sizing` in `crates/layout-css/tests/layout.rs`. No snapshot
  changes; no WPT test changes.
- `abs-stretched-definite-height`: an absolute box with `top` and `bottom` and an auto height
  got its height from the offsets only after the layout of its children, so a percentage
  height or a flex or grid fill in it had no basis. CSS 2.1 §10.6.4 and CSS Sizing 3 §4: that
  height is definite. `resolve_absolute` now lays out the box with that height as its
  `height`. Test: `stretched_absolute_box_has_a_definite_height` in
  `crates/layout-css/tests/layout.rs`. WPT: `css-flexbox/flex-abspos-inset-nested-002` now
  passes. No snapshot changes.
- `replaced-percent-height-auto`: a percentage height of a replaced box with no definite basis
  fell back to the `height` attribute, and a log line said that the box had "no basis". CSS
  2.1 §10.5: the percentage behaves as `auto`, and the attribute is a presentational hint that
  the percentage won over, so the box takes its intrinsic size and ratio. This is the
  specified behaviour, so the log line is removed. Test:
  `replaced_percentage_height_with_no_basis_is_auto` in `crates/layout-css/tests/layout.rs`.
  No snapshot changes; no WPT test changes.
- `table-column-budget-log`: `add_column_hint` stopped at `MAX_GRID_COLS` with no log line,
  so the columns of column boxes past the limit were lost silently. It now gives the number
  that it did not make, and the table logs one line with the total. Test:
  `column_hints_stop_at_the_limit` in `crates/layout-css/src/table.rs`. No snapshot changes;
  no WPT test changes.
- `vertical-extent-used-height`: the overflow check of a vertical writing-mode run read the
  `height` of its box as a number of points, so `50%` was 50 points and `10em` was 10. It now
  uses the used content height (`cb_height`). Test:
  `vertical_run_overflow_uses_the_used_height` in `crates/layout-css/tests/layout.rs`. No
  snapshot changes; no WPT test changes.
- `outer-shadow-rounded`: the outer `box-shadow` of a rounded box was a rectangle, and it was
  clipped out of the rectangle of the box. CSS Backgrounds 3 §7.1 and §7.1.1: the shadow has
  the radii of the border box grown by the spread (a radius below the spread grows by
  `s × (1 + (r/s − 1)³)`), and it is painted only outside the rounded border box. The
  `ShadowItem` of an outer shadow now has the radii of the border box;
  `CornerRadii::spread` gives the radii of the shape, also for an inset shadow with a negative
  spread. Tests: `rounded_box_paints_a_rounded_outer_shadow` in
  `crates/layout-css/tests/layout.rs`, `spread_radii` in `crates/layout/src/radii.rs`. No
  snapshot changes; no WPT test passes or fails from it (`box-shadow-border-radius-001` has
  10 fewer different pixels).
- `background-repeat-style`: `background-repeat` took only `repeat`, `repeat-x`, `repeat-y`
  and `no-repeat`, so `space`, `round` and a two-value `<repeat-style>` made the declaration
  invalid. CSS Backgrounds 3 §2.4: one or two of `repeat | space | round | no-repeat`.
  The style keeps a `BackgroundRepeat` (a `RepeatKind` for each axis), also from the
  `background` shorthand; `BackgroundImageItem` has a `TileRepeat` for each axis. `round`
  scales the tile so that a whole number of tiles fills the positioning area, and an auto size
  on the other axis keeps the ratio (§3.9); `space` puts the whole tiles that fit from edge
  to edge with equal gaps, or one tile at its position if only one fits. Tests: `backgrounds`
  in `crates/css/src/apply.rs`, `round_tiles` in `crates/layout/src/lib.rs`, `space_tiles` in
  `crates/layout-paint/src/background.rs`. WPT: 5 now pass (`background-repeat-round-1a`,
  `-1e`, `background-repeat-space-2`, `-6`, `-10`). No snapshot changes.
- `css-wide-keywords` (found with the WPT set): the cascade did not know `inherit`, `initial`
  and `unset`, so a declaration with one of them was not valid (or, for `font-family`, named
  a family "inherit"). CSS Cascade 4 §7.3: each longhand of the property takes the computed
  value of the parent, the initial value, or (for `unset`) the one of the two that the
  property takes when it is not given. `revert` is not supported and stays not valid. Test:
  `css_wide_keywords` in `crates/css/src/cascade.rs`. WPT: 2 now pass
  (`css-tables/row-group-margin-border-padding`, `CSS2/text/text-transform-005`). No snapshot
  changes.
- `border-line-width-currentcolor` (found with the WPT set): the initial border width was 0
  and the initial border colour transparent, a `border` shorthand with no colour took the
  `color` at the time of the declaration, `thin`, `medium` and `thick` were not widths, and
  `currentcolor` was not a border colour. So `border-style: solid` alone painted nothing, and
  `border: medium solid` was not valid. CSS Backgrounds 3 §3.2 and §3.3: the initial width is
  `medium` (3px), the initial colour `currentcolor`, a `<line-width>` is `thin | medium |
  thick` or a length of 0 or more (not a percentage); the computed width of a side with the
  style `none` or `hidden` is 0. A `currentcolor` side (`border_current_color`) gets the final
  `color` of the element at the end of the cascade, whatever the order of the declarations;
  `inherit` takes that computed colour (CSS 2.2 §6.2.1, as `CSS2/cascade/inherit-computed-001`
  expects). A collapsed table border with the style `none` has no width (a DOCX style keeps
  the initial width). Tests: `boxes` and `backgrounds` in `crates/css/src/apply.rs`,
  `invalid_var_unsets_longhands` in `crates/css/src/cascade.rs`. No snapshot changes. WPT: no
  test now passes. Two tests that passed by error now fail: `CSS2/borders/border-005.xht` (its
  reference has its style in a CDATA section, which the HTML parser reads as CSS junk, and
  the test uses `in`, which is not supported; before, both pages had no border) and
  `css-tables/col-definite-size-001` (the reference has empty cells with `border-style:
  solid`; they are now painted, and the test shows that columns from `col` boxes with no
  cells are not laid out as the reference expects; before, both pages had the same wrong
  widths).
- `table-col-width-no-cells` (found with the WPT set): in `table-layout: auto` the width of
  a column box was used only for a column with a cell, so a column of `col` boxes with no
  cell had the width 0. CSS Tables 3 §3.9.2: the min-content width of a column is at least
  its width. Test: `column_width_holds_with_no_cells` in `crates/layout-css/tests/layout.rs`.
  No snapshot changes. WPT: no test passes from it; the first table of
  `col-definite-size-001` is now as in its reference. That test still fails: a column with no
  cell and an auto or percentage width keeps its border spacing, and its reference has none
  (not fixed: CSS Tables 3 does not define it).
- `css-import-sheet-urls` (HTML, found 2026-12-05): a URL in a linked stylesheet (`url()`,
  `@font-face` `src`) was resolved against the document, not against the stylesheet (CSS
  Values 4 §4.5.1), and `@import` was not read. Now `Stylesheet::imports` has each `@import`
  before the first other rule (CSS Cascade 4 §2.1; `@charset` and an `@layer` statement can
  come before it), and `Stylesheet::map_urls` resolves each URL of a linked sheet against
  the URL of the sheet (`crates/layout-css/src/sheets.rs`). The imported sheets are read
  through the same `ResourceLoader`, before the sheet that imports them, with the media type
  of the `@import`; 16 levels at most, and a sheet that is in the chain of its importers is
  not read again (each skip is logged). Tests: `import_preludes`, `value_urls`
  (`crates/css/src/import.rs`), `sheets` (`crates/css/src/parse.rs`),
  `urls_against_a_sheet` (`crates/layout-css/src/sheets.rs`) and
  `linked_sheets_import_and_resolve_urls` (`crates/layout-css/tests/layout.rs`). WPT: 5 now
  pass (`CSS2/cascade/at-import-002`, `-006`, `CSS2/media/media-dependency-002`, `-004`,
  `-005`). No snapshot changes.
- `grid-abspos-area-cb` (Layout, found 2026-12-05): an absolutely positioned child of a grid
  container with grid lines used the padding box of the grid as its containing block. CSS
  Grid 2 §9.1: its containing block is its grid area; an `auto` line, a line that is not in
  the grid (also by a span), and a span from an `auto` line are the padding edge; lines in the
  wrong order change places and an end line equal to the start line is removed (§8.3.1). A
  line between two tracks is the edge of the track in the area, not of the gap.
  `DeferredAbs::area` (`GridAreaCb`) has the edges, from the content box of the grid; RTL
  mirrors the columns. A grid with no items now has its explicit tracks (before, it had no
  content). Test: `absolute_grid_child_uses_its_grid_area` in
  `crates/layout-css/tests/layout.rs`. WPT: 1 now passes
  (`css-grid/abspos/positioned-grid-items-negative-indices-003`); 4 others differ in fewer
  pixels. Most of the other `css-grid/abspos` tests use `#grid > div`: the child combinator
  is not supported, so the positions do not apply. `subgrid/abs-pos-002` differs in more
  pixels: subgrid is not supported, so the area comes from wrong tracks. No snapshot changes.
- `css-selector-combinators` (found with the WPT set): a selector with `>`, `+` or `~` was
  dropped, so its rule never applied. Selectors 4 §16: `>` takes the parent, `+` the previous
  element sibling, `~` a previous element sibling. `Selector` now has a combinator between each
  two compound selectors; matching tries each candidate of a descendant or general-sibling
  combinator (the nearest ancestor is enough when only descendant combinators come before).
  `Node::prev_sibling` is new (HTML: `ElementRef::prev_sibling`; SVG: the previous child of the
  parent). A combinator with no compound selector on one side makes the selector invalid.
  Tests: `combinators` and `dropped_selectors` (`crates/css/src/selector.rs`),
  `sibling_indexes` (`crates/html/src/lib.rs`). No snapshot changes. WPT: 19 now pass. 38 tests
  that passed by error now fail: their test and reference both lost the `>` rules and showed
  the same wrong page. With the rules they show other gaps: an SVG background image (8,
  `background-size/vector`), multicol (5), print fragmentation of a flex column (1), writing
  modes (6), the static position and self-alignment of an absolutely positioned child of a
  grid or flex container (10), `flex-wrap: balance` (3), `border-image` (1), a percentage
  `gap` (2), a column flex container that wraps at its `max-height` (1), and named lines in
  `repeat(auto-fill, …)` (1).
- `gap-percent` (found with the WPT set): a percentage `column-gap` or `row-gap` of a grid or
  flex container was 0. CSS Box Alignment 3 §8.1: it is of the content box, the width for
  `column-gap` and the height for `row-gap`. With a height that is not definite, a percentage
  `row-gap` stays 0 (the second pass of §8.1, which resolves it against the used height for the
  layout of the content, is not done; `grid-gutters-011` needs it). Test:
  `percentage_gaps_use_the_content_box` in `crates/layout-css/tests/layout.rs`. WPT: 1 now
  passes (`css-grid/alignment/grid-gutters-007`). No snapshot changes.
- `svg-zero-viewbox` (found with the WPT set): a `viewBox` with a width or a height of 0 was
  ignored, so the content was painted with no viewBox. SVG 2 §8.6: a value of 0 disables the
  rendering of the element; a negative value is an error (the viewBox is ignored). The root
  `svg`, a `symbol`, a `marker` and a `pattern` with such a viewBox now paint nothing
  (`ViewBox::disables_rendering`). Test: `zero_view_box_disables_rendering` in
  `crates/svg/src/scene/mod.rs`. No snapshot changes. WPT: no change by itself; with
  `dir-loader-svg-type` the 4 `background-size/vector/zero-*` tests pass.
- `dir-loader-svg-type` (found with the WPT set): `DirLoader` gave a `.svg` file no content
  type, and the SVG cache reads a resource as SVG only with the type `image/svg+xml`. So an
  SVG image or background from a file was not drawn. `.svg` now has the type `image/svg+xml`
  (the WPT test loader is changed in the same way). Test: `dir_loader` in
  `crates/resource/src/lib.rs`. No snapshot changes. WPT: 31 now pass
  (`css-backgrounds/background-size/vector`); the rest of that folder differs in the default
  size of an SVG image with no or percentage dimensions (CSS Images 3 §5.3).
- `paged-positioned-body` (Layout, found 2026-12-05): in pages, the copy of a relatively
  positioned body had no positioned list, and the body itself stayed in the positioned list of
  the root. So the whole body (all its blocks) was painted again on the first page, and its
  absolutely positioned children only there, at the offset of their own page. Now the
  positioned children of the body go to the page of their position, in the list of the body
  copy of that page (CSS 2.1 §10.1: the body is their containing block), and the body copy
  takes the place of the body in the positioned list of the page root. Test:
  `positioned_children_of_a_positioned_body_are_paged` in `crates/layout-css/tests/layout.rs`.
  No snapshot changes. WPT: no change.
- SVG, CSS and layout (2026-12-06). WPT: 373 of 1205 passed before, 435 pass now; each fix
  writes `testdata/wpt/expected-fail.txt` again.
  - `svg-memo-viewport`: the clip, mask, marker and filter memos had the element id as their
    only key, so a reference in a second viewport used the result of the first. The key holds
    the viewport. Snapshot: `svg/resvg/…/recursive-5` (marker), now correct.
  - `svg-mask-cycle-cascade`: `mask_ref_cycles` read the raw `mask` attribute; it reads the
    cascaded property, so a `mask` from `style` or a sheet is in the cycle check.
  - `svg-display-referenced`: `display: none` on a `clipPath`, a `marker` or an ancestor hid the
    referenced content; `display` does not apply there (SVG 2 §15.5, §11.6).
  - `svg-stroke-percent`: percentage `stroke-width`, `stroke-dasharray` and
    `stroke-dashoffset` resolved against 0; they resolve against the viewport diagonal.
    Snapshot: `svg/resvg/…/stroke-dashoffset/percent-units`, now correct.
  - `svg-viewbox-viewport`: content inside a `viewBox` resolves percentages against the
    `viewBox`. The `x`/`y` percentages of a pattern with a `viewBox` were correct; a test
    shows it.
  - `svg-style-import`: an SVG `<style>` reads its `@import` rules with the loader of the
    document; an SVG image (no other resource) skips them with a log line.
  - `css-single-token`: `parse_grid_line` and `first_length` accepted tokens after the value.
  - `css-keyword-case`: keywords such as `line-height: NORMAL` are ASCII case-insensitive.
  - `css-border-longhands`: invalid `border-*-style` and `border-width` values are refused.
  - `css-inset`: the `inset` shorthand is read.
  - `html-sheet-order`: `<style>` sheets came before all `<link>` sheets, and `<link media>`
    was ignored. The sheets are in document order with their media; a link that is not
    `stylesheet`, or is `alternate`, is skipped. Test:
    `style_and_link_sheets_are_in_document_order`.
  - `css-clip`: `clip: rect()` (commas or spaces, `auto` sides) clips absolute and fixed boxes;
    the painter skips the content of an empty clip, which it ignored before. Test:
    `clip_rect_clips_an_absolute_box`. WPT: +9 (`clip-004` …). `abspos-overflow-hidden-001-print`
    now fails: `vh` is not supported, so the outer box is 0 high and its `overflow: hidden`
    correctly hides the child; it passed only because the empty clip was ignored.
  - `css-positioned-tree-order`: relative and absolute boxes with the same z-order paint in
    tree order (`(z, tree_order)`).
  - `css-flex-column-max-height-wrap`: a column flex container with an auto height wraps at
    its `max-height` (`HeightLimits`). Test: `column_flex_wraps_at_its_max_height`.
  - `css-grid-percent-row-gap`: a percentage row gap in an auto-height grid is 0 while the
    height is found, then resolves against the used height. Test:
    `percentage_row_gap_resolves_against_the_used_height`.
  - `css-grid-abspos-self-align`: an absolutely positioned grid child with two auto insets on
    an axis is self-aligned in its grid area; `self-start`, `self-end`, `left`, `right` and
    `last baseline` are read. WPT: +12.
  - `css-grid-implicit-before`: a grid line before the explicit grid was clamped to line 1; it
    makes implicit tracks there (the auto-track list in reverse).
  - `css-grid-item-margins`: grid track sizing and placement ignored item margins, padding
    and border; auto margins take the free space, and a stretched height stays in its min/max.
    Test: `grid_item_margins_are_in_the_grid_area`. Snapshot: `htmldoc/index.html` p1, the
    content below the fieldset moves 2 px (the legend margin counts). WPT: +14.
  - `css-content-distribution-normal`: the initial `justify-content`, `align-content`,
    `align-items` and `justify-items` were start or stretch; they are `normal`. In grid only
    `auto` max tracks stretch (§12.8), a replaced item aligns to start, and an auto-width
    inline grid shrinks to its columns. Test: `normal_content_distribution_stretches`. WPT:
    +9; `positioned-grid-items-negative-indices-003` now fails from a pixel seam (the layout
    is exact; see the painter item below).
  - `min-content-empty-line`: in `measure_content_uncached`, an empty line took one glyph, so
    "a bcdef" after a leading space measured as "a" and "bcdef". Test:
    `min_content_measures_the_word_after_a_leading_space`.
  - `bg-natural-size`: an SVG background with no width, height or ratio is sized by CSS Images
    3 §5.3.2 (`NaturalSize::concrete`); a gradient has no natural size. Test:
    `missing_natural_sizes_come_from_the_area`. WPT: +18.
  - `split-bfc-floats`: a block that is a formatting context and breaks across pages gave its
    `floats` list to both parts, so each float was painted on each page and cut by the part's
    clip. `distribute_floats` gives each float to its part, which grows to hold it. Test:
    `split_formatting_context_gives_each_float_to_its_part`.
  - `css-gap-legacy-aliases`: `grid-gap`, `grid-row-gap` and `grid-column-gap` are aliases.
- `xlsx-date-layout-no-panic`: `next_date_chunk` (`crates/xlsx/src/time.rs`) panicked on a
  layout that is not a date layout. It returns `Option`, and `parse_date` gives no match.
  Tests: `non_date_layouts_match_nothing`, `cache_name_layouts_are_date_layouts`.
- `pptx-indent-level-range`: `write_bullet_run` used `level + 1` with wrapping on an `i64`
  level, so a large level opened that many `<ul>` and a negative one wrote an `<li>` outside a
  list. `Paragraph.level` is a `usize` in 0..=8 (`ST_TextIndentLevelType`): 0 or less, or not
  a number, is 0; above 8 or an overflow is 8. Test: `level_is_in_the_drawingml_range`.
- `docx-layout-panic-log`: a DOCX layout panic gave an empty page with no warning.
  `layout_or_empty_page` (`document.rs`) logs it for DOCX and HTML. Test:
  `layout_panic_is_logged`.
- `xlsx-edit-row-limits`: the editor's style setters checked only `row < 1`/`col < 1`, and
  `set_row_height`/`ensure_row` accepted 0, negative rows and rows past 1048576. `check_row`
  and `check_cell` apply the sheet limits; `ensure_row` returns `Result` and gives the parse
  error of a part that does not parse. Public API: `set_row_height`, `clear_row_height` and
  `clear_row_style` return `Result`; `Error::NoSheetData` is removed. Test:
  `row_and_style_setters_check_the_sheet_limits`.
- `xlsx-edit-xml-chars`: the editor's `xml_escape` (notes, pivot tables) wrote characters that
  XML 1.0 §2.2 does not allow, so Excel could not read the part. It uses
  `omnidoc_xml::escape::attr`, which drops them. Test:
  `notes_drop_characters_that_xml_does_not_allow`.
- `docx-note-ref-id-0`: the writer dropped `FootnoteRef(0)` and `EndnoteRef(0)`, from a Go
  "0 = none" sentinel. An id is `ST_DecimalNumber`, and 0 is not reserved (ECMA-376 17.11.14,
  17.11.7; `w:type` marks the separators). Test: `note_reference_of_id_0_is_written`.
- `xml-simple-case-fold`: `equal_fold` matched İ (U+0130) with `i` and did not match ς with
  σ/Σ. It uses Unicode simple case folding (C+S) from `crates/xml/data/CaseFolding.txt`
  (Unicode 16.0.0); `tests/case_fold_table.rs` checks and (with `--ignored`) regenerates
  `src/case_fold_table.rs`. Test: `equal_fold_is_simple_case_folding`.
- `markup-keyword-ascii-case`: `rel=stylesheet`, `type=text/css` and `@import` used
  `equal_fold`; HTML and CSS keywords are ASCII case-insensitive only ("ſtylesheet" is not a
  stylesheet). Tests: `sheets_and_links`, `style_type_and_import_are_ascii_case_insensitive`.
- `xml-unmarshal-strict` (leniency rejected): `unmarshal::root` and `Part::parse` accepted
  content after the root and a DOCTYPE, and the readers took the last copy of a repeated
  element that the schema allows once. Now one root and only Misc after it (XML 1.0 §2.1), no
  DTD (OPC M1.17), and `one()`/`kids2` report repetition in EPUB, PPTX, the XLSX workbook,
  shared strings, styles, comments and pivots. Public API: `kids2` returns `Result`; new
  `Repeated`, `ShapeError`, `one()`; new `XmlError` variants `TextOutsideRoot`, `AfterRoot`,
  `Repeated`. Tests: `root_is_the_one_element_of_a_well_formed_document`,
  `a_single_element_is_not_repeated`, `one_root_and_no_text_outside_it`,
  `repeated_package_elements_are_errors`, `repeated_presentation_elements_are_errors`,
  `repeated_single_elements_are_errors`.
- `checked-arithmetic`: wrapping arithmetic in zip (offsets and sizes past `i64::MAX` are
  `Error::Format`; `dos_time` clamps each field so a field cannot overflow into the next),
  docx (relationship ids, `w:hanging`: a negative value is not a valid `ST_TwipsMeasure`),
  `omnidoc/src/docx.rs` (list counters, merge columns) and the CLI page numbers. Kept on
  purpose: CRC32, the SFNT checksum, RC4, the PNG/TIFF predictors (mod 256), the image LCG and
  the HEVC arithmetic. Tests: `zip64_offset_past_the_limit_is_a_format_error`,
  `dos_time_fields_stay_in_their_bits`, `hanging_is_a_non_negative_measure`,
  `new_relationship_ids_do_not_wrap`, `hanging_indent_does_not_wrap`,
  `list_counter_does_not_wrap`, `grid_span_past_the_limit_does_not_wrap`, `pages`.
- `inline-table-generator`: `inline/src/tables.rs` had no generator. `tests/unicode_tables.rs`
  builds it from `icu_properties` 2.4 (Unicode 18.0.0); the grapheme, Extended_Pictographic
  and mirror tables move from about Unicode 13 to Unicode 18. Test: `tables_are_current`.
- `font-encoding-generator`: `font/src/encoding.rs` had hand-written tables, and its glyph
  names lacked the 63 accented letters, `quoteleft`, `quoteright` and `sfthyphen`, so
  `/Differences` with `eacute` gave character 0. `src/encoding_tables.rs` is generated from
  `data/glyphlist.txt` (AGL 2.0) and `data/latin-encodings.txt` (Annex D codes). Tests:
  `tables_are_current`, `latin_names_have_their_characters`.
- `xls-charmap-generator`: `xls/src/charmap.rs` had no generator. `data/dos-code-pages.txt`
  (CP437/850/852/855/858/860/862/863/865) and `tests/charmap_table.rs` regenerate it; all 2304
  values are the same. Test: `tables_are_current`.

  None of these changes a snapshot.
- `tiff-predictor-depths`: TIFF predictor 2 returned the data unchanged for each depth other
  than 8 bits. Each component is now the sum of its difference and the same component of the
  pixel to its left, modulo 2^bpc (TIFF 6.0 §14; ISO 32000-1 7.4.4.4); 16-bit samples are
  big-endian; packed components start at the high bit of a byte-aligned row. Test:
  `tiff_predictor_all_depths`. No snapshot changes.
- `postscript-plrm-errors`, `postscript-round-half-up`: in a PostScript calculator function,
  `div`/`idiv`/`mod` by zero, a non-finite `div`, an `exp` that overflows (or 0 to a negative
  power, or a negative base with a non-integer exponent) are `undefinedresult`, and `sqrt` of a
  negative number and `ln`/`log` of 0 or less are `rangecheck` (PLRM 8.2); they go to the
  function error path (zeros clamped to `/Range`, one warning). Before, each gave 0. `round`
  gives the greater integer for a half (−2.5 → −2). Tests: `arithmetic_errors_follow_the_plrm`,
  `round_halves_go_up`. No snapshot changes.
- `filter-abbreviations-inline-only`: the filter abbreviations (`AHx`, `A85`, `LZW`, `Fl`,
  `RL`, `CCF`, `DCT`) were accepted on each stream; ISO 32000-1 Table 93 allows them only in
  inline images. `decode_inline_image` writes them out in full; a full key wins over its
  abbreviation by an explicit rule (before, by `BTreeMap` order). `DCT` in an inline image now
  decodes. Tests: `abbreviated_filter_names_are_unknown`,
  `abbreviated_filter_is_not_a_stream_filter`, `inline_image_abbreviations`. No snapshot
  changes.
- `pdf-page-out-of-range`: a PDF page index past the end gave `ErrorKind::Other`; now
  `PageOutOfRange`, as for the other formats. Test: `crates/omnidoc/tests/page_index.rs`.
- `webp-key-frame`: a lossy WebP whose frame is not a key frame gave 0 × 0; RFC 9649 §2.5
  requires a key frame, so it is `ConfigError::WebpHeader`. Test:
  `webp_frame_that_is_not_a_key_frame_is_an_error`.
- `hevc-pps-per-slice`: each slice header was parsed with the PPS of the lowest id (again only
  when there was more than one PPS). Now `slice_pps_id` reads `slice_pic_parameter_set_id`, each
  header is parsed once with the PPS that it names, an absent PPS is `MissingPps`, and slices
  that name different PPSs are an error (H.265 7.4.7.1). An `expect` is gone. Test:
  `each_slice_uses_the_pps_that_it_names`. No snapshot changes.
- `osfont-ttc-face`: `OsFontProvider::load_styled` returned the whole TTC and ignored the face
  index of fontdb, so bold Helvetica (`Helvetica.ttc`) was face 0. `collection_face` copies the
  requested face to a standalone SFNT with checked reads. Tests:
  `collection_face_is_the_requested_face`, `bold_face_of_an_installed_collection` (skipped when
  Helvetica is not installed).
- `pdfwrite-font-descriptor`: each written font was `DTACUL+Embedded` with Flags 4 and
  ItalicAngle 0. `Face::info` reads the PostScript name, italic angle, fixed pitch, weight and
  serif class (SFNT `name`, `post`, `OS/2`, `head`; Type 1 clear text). The descriptor sets
  FixedPitch, Serif, Italic, ForceBold, and exactly one of Symbolic and Nonsymbolic (ISO
  32000-1 9.8.2). Only a TrueType subset gets a six-letter tag (9.6.4); a CIDFontType0 Type0
  BaseFont is `name-Identity-H`. Tests: `face_info`, `written_pdf_keeps_bold_and_italic`.
- `extract-synthetic-emphasis`, `extract-emphasis-blocks`: extraction marks a glyph bold in
  render mode 2 or 6, and italic when its rendering matrix leans right by a tangent above 0.1
  (`SYNTHETIC_SLANT`). Headings use the runs of the block, and table cells keep the style of
  their words (`blocks::style_runs`); `Block::text` is removed. Tests:
  `synthetic_bold_and_slant`, `emphasis_in_headings_and_cells`. Snapshot change:
  `external/pdf/google-doc-document.pdf/out.md`: the table's header row and first column are
  bold (`Arial-BoldMT`, bold in `p1.png`).
- `xlsx-rgb-hex` (found 2026-12-06, security): `normalize_rgb` checked only the length of a
  colour, and `cell_style_attr` wrote the fill colour into a `style` attribute with no escape,
  so a crafted `rgb` value put markup into the HTML of a workbook. Now a colour must be 6 or 8
  hex digits (ECMA-376 `ST_UnsignedIntHex`), and the HTML writer escapes the attribute (a
  caller can build a `Cell` by hand). Tests: `rgb_is_hex_only` (`crates/xlsx/src/parse.rs`),
  `style_attribute_is_escaped` (`crates/omnidoc/src/xlsx.rs`). No snapshot changes.
- `cli-margin-zero` (found 2026-12-06): `omnidoc convert --margin 0` gave the default margin,
  not no margin, although the help says "0 for none". Now an absent flag is the default of the
  writer, 0 is no margin, and a negative or non-finite value is an error. Test: `margin` in
  `crates/omnidoc-cli/src/convert.rs`. No snapshot changes.
- `css-absolute-units` (found with the WPT set): a property value read only `px`, `pt` and
  `em`, so `in`, `cm`, `mm`, `Q` and `pc` made the declaration invalid, and `pt` was the same
  as `px`. Now each absolute unit is its fixed ratio of `px` (CSS Values 4 §6.2: 1in = 2.54cm =
  96px = 72pt = 6pc = 101.6Q), in values, in `@page` and in filter lengths
  (`omnidoc_css::absolute_unit_px`). Tests: `absolute_units_are_px`,
  `filter_lengths_have_the_css_absolute_units`. No snapshot changes. WPT: 13 more pass; 25 that
  passed by error now fail. In each of the 25, the test and its reference both lost their
  `in`/`cm`/`mm`/`pt` declarations, so both showed the same wrong page. With the units read,
  they show other gaps: `clip` (9, `visufx/clip-*`), print fragmentation (8), and margin and
  border tests of CSS2 (`margin-left-044`, `margin-right-065`, `padding-left-025`,
  `padding-right-015`, `border-left-applies-to-012`, `border-right-width-058`, `floats-005`,
  `list-style-position-applies-to-001`), which are open in "Wrong output (fix):".

### Go defects to fix after the port (audit, 2026-12-04)

Owner rule, 2026-12-04: the port does not copy Go bugs blindly. The items below were copied
before the rule; the owner decided to finish the port first and then fix them. The differential
tests are deleted: each fix now gets a test, its snapshot changes in `testdata/snapshots/`, a
rule name, and a line in `CHANGELOG.md`.

Wrong output (fix):

- Image headers (found 2026-12-06): the tests that PORTING names for this module
  (`crates/omnidoc/tests/image_config.rs`, `detect.rs`, `epub.rs`, `crates/zip/tests/zip.rs`)
  are not in the repository; the unit tests in `image_config.rs` are new (2026-12-06).
- Found while narrowing visibility (2026-12-06):
  - `crates/layout-css/src/inline_layout.rs` `measure_content_uncached`: glyphs of `rest` may
    be skipped when `break_next` gives an empty line.
- Rust patterns (found 2026-12-06):
  - Four `catch_unwind` guards stay: two in `crates/heif/src/lib.rs` cover only our own code
    (`omnidoc-hevc`, `heif`: about 370 index expressions that a hostile file reaches); the one
    in `crates/omnidoc/src/extract/collect.rs` also covers `skrifa`, `zune-jpeg` and
    `hayro-jbig2`, and the one in `crates/pdfwrite/src/page.rs` also covers `vello_cpu` and
    `skrifa`. To remove the two HEIF guards, the decoder must be shown free of panics; a fuzz
    harness is the way to find the inputs that panic.
  - "Go `X`" doc comments and Go-style message texts: done (2026-12-06). The comments of the
    Rust code describe each item on its own terms; none names Go. What remains: the Go font
    family (`assets/gofont/`, a font name), the rule ID `no-go-int-wrap-pdf`, and the MIT
    attribution of the glyph name table (`crates/font/src/glyph_names_table.rs`).
  - Visibility: done (2026-12-06). The items that only their own crate uses are `pub(crate)`
    or private (the `unreachable_pub` lint, and a search of the other crates for each item
    that the crate root exports), and the dead code that this showed is removed. The public
    API of `omnidoc`, `omnidoc-xlsx`, `omnidoc-docx`, `omnidoc-xls` and `omnidoc-resource` (the
    loader of `OpenOptions`) does not change. Public fields are not narrowed. Types that a
    public field or signature uses stay `pub` in their private module. The list is in
    `CHANGELOG.md`.
  - Crate merges: done (2026-12-06). `omnidoc-function` is the module `function` of
    `omnidoc-raster`, and `omnidoc-svgwrite` is the module `svgwrite` of `omnidoc`: each had
    one user and no use alone. The other crates stay: each is a natural unit (a format, a
    layer or a backend), or has more than one user.
  - Sentinel values: the public options, the layout boxes, the DOCX model and the RTF and
    XLSX readers use `Option`, enums and `usize` now. Sentinels that remain: the one-based
    `i64` row and column of the XLSX editor API (about 29 functions; `column_name` and
    `cell_ref` give "" below 1); `BoxNode::col_span`/`row_span` (0 when not a cell) and
    `sem_tag` ("" for none); the `paged`/`explicit_size` bool pairs in `OpenOptions` and
    `PagedConfig`; the `i64` sibling positions in `omnidoc_css::SiblingIndex`; the PPTX model
    `level`, `grid_span` and font size 0; `Run::color` alpha 0 for "not set" in
    `omnidoc_inline`; the margin box extent "0 or less".
  - Global state: the proxy settings and the connection pool of `HttpLoader` were process
    globals; each loader owns them now. The system font scan (`system_fonts()`) stays one
    process-wide cache: a font installed after the first scan is not seen.
  - Own code where a crate exists (phase 4):
    - The command line flags: done (2026-12-06). The port of Go `flag` is replaced by `clap`
      (see "Command line").
    - One escaper: done (2026-12-06). `omnidoc_xml::escape` is the one escape of XML and HTML
      output: `text` and `attr` (the OOXML and EPUB writers; the characters that XML does not
      allow are dropped), and an `Escape` constant for each other rule set that a writer had,
      so that no output changes: `XML_QUOTES` (SVG writer), `DOM` (`dom`; named `ETREE` until phase 4), `MARKUP_TEXT`
      and `MARKUP_ATTR` (HTML writer, the HTML that the readers build, the XLSX editor),
      `HTML` (RTF reader, Go `html.EscapeString`) and `HTML_SERIALIZE` (`omnidoc-html`).
      The SVG writer now depends on `omnidoc-xml`. Not unified, because the output would
      change: the XLSX editor keeps a character that XML does not allow (see below).
    - The `zip` crate: done (2026-12-06), decision: keep `crates/zip`. `zip` 9.9.0
      (`default-features = false`, feature `deflate`) was compared with our reader and writer,
      by its source and by a test on hand-made archives. These guarantees are lost:
      - Duplicate names: `ZipArchive` keeps the entries in an `IndexMap` by name, so two
        entries `a` become one (the later data at the place of the first). Our list keeps
        both, and the XLSX editor writes both again. The `zip` writer refuses a duplicate
        name.
      - The record count: `zip` reads exactly the count of the end record (and falls back to
        an earlier end record when a header fails). An end record with count 1 before a
        directory of 2 headers opens with 1 entry; ours refuses it ("unexpected end of
        data"). Our low-16-bit rule (more than 65535 entries without ZIP64) is lost.
      - The disk number: `zip` refuses an end record with disk number 1 ("Multi-disk ZIP
        files are not supported"); ours ignores it.
      - Checksums: `zip` checks a CRC of 0 (an entry with CRC 0 in both headers gives
        "Invalid checksum"); ours skips the check, as the format rule says. `zip` does not
        read the data descriptor; ours checks its CRC (a descriptor flag with no descriptor
        is an error for us and is accepted by `zip`).
      - The errors are `std::io::Error` texts after the first read, so the variants of
        `omnidoc_zip::Error` (`Checksum`, `Format`, `UnexpectedEof`, `Corrupt`), which are
        in the public `omnidoc::Error`, cannot be given back with certainty.
      - The writer output changes: version 10 (stored) where ours writes 20, the host system
        (by default Unix, or DOS on a Windows build; an option can set it) and the permission
        bits in the external attributes, and a different deflate encoder
        (`zlib-rs`, not `miniz_oxide`), so each DOCX, XLSX, PPTX and EPUB file that omnidoc
        writes changes. Names must be `str`: a name that is not UTF-8 (the XLSX editor writes
        the name of the input part again) cannot be written.
      - Kept, or possible with a wrapper: the size limits against zip bombs (a `take` of
        the limit around the entry reader; `zip` also stops at the declared size), names as
        bytes (`name_raw`), the raw bytes of an entry (`data_start` and the compressed size).
      The dependency is removed again. `zip` 9.9.0 also brings `zopfli`, `typed-path`,
      `indexmap`, `nix`, `getrandom` and others to the tree. The recorded transcript test
      that the "ZIP archives" section names (`crates/zip/tests/zip.rs`) is not in the
      repository; the compare test is not kept either.
    - The `imagesize` crate: done (2026-12-06), decision: keep `image_config.rs`.
      `imagesize` 0.15.0 (MIT, no dependencies) gives the same size on each of the 67 PNG,
      JPEG, GIF and WebP files under `testdata/`, and reads less of the file. But it does not
      check the header, so the open of a damaged image changes (a test on hand-made headers):
      - PNG: it reads the size at offset 16 with no check of the chunk type, the CRC or the
        values. A wrong IHDR CRC and a width of 0 give a size (ours: "invalid checksum",
        "non-positive dimension").
      - JPEG: it takes the first SOF marker of any type. A lossless (SOF3) or 12-bit image
        gives a size (ours: "unsupported JPEG feature").
      - GIF: it does not check the version or the global colour table (`GIF89b` and a cut
        table give a size; ours: an error).
      - WebP: it reads the VP8 size with the two scale bits, and a frame that is not a key
        frame (16x32 with scale bits gives 49168x32; ours 16x32, and 0x0 for a frame that is
        not a key frame). The VP8L signature is not checked.
      - The errors are three kinds with no detail (`NotSupported`, `CorruptedImage`, an I/O
        error), so the texts of `ConfigError` in the open error are lost.
      The image frontend would then make a page for an image that the decoder cannot draw.
      No dependency is added. The recorded test that the frontends section names
      (`tests/image_config.rs`) is not in the repository, and `image_config.rs` has no unit
      tests.
- CSS and layout (found 2026-12-05 and 2026-12-06, with the WPT set):
  - The CSS2 margin, padding and border tests that `css-absolute-units` exposed (for example
    `margin-left-044`) fail in their references, not in the layout: the 8 references put
    `<![CDATA[ … ]]>` in `<style>` of an `.xht` file, which the harness parses as HTML, so the
    first rule is invalid and the reference is blank (125 `.xht` files of the WPT tree use
    CDATA). The fix is an XHTML (XML) parse path, used for `.xht`.
  - Leading collapsible spaces are not removed at the start of a line (CSS Text 3 §4.1.2):
    in `<div>   foo</div>` the first glyph is at x=4 (`anonymous-grid-items-001`). The fix
    changes many snapshots.
  - The painter does not snap to pixels: backgrounds that overlap at a fractional edge show a
    seam (`positioned-grid-items-negative-indices-003`).
  - A table does not stretch as a grid or flex item; it keeps its shrink-to-fit width.
  - Not supported: `fit-content()` grid tracks; `width`/`max-width: min-content |
    max-content | fit-content`; `vh` and `vw` (64 WPT tests); `calc()` (`grid-gutters-011`).
    `grid-gutters-016`: an inline grid with a percentage column gap shrinks with no new
    layout.
  - A `min-content` track uses the max-content contributions when it sizes its limit. The
    height of a stretched grid item is not definite for its children, so a nested grid with
    `1fr` rows is 0 high.
  - The static position of an absolutely positioned box in a block is approximate (the
    start of the containing block). `media_from_prelude` gives All for an unknown media type.
  - Seen in the code, not tested: in `split`, `set_height` keeps the old clip height (its
    only caller lays out at the definite height); `slice_wrapper_for_page` makes a wrapper
    higher but not its `clip_rect` (no wrong result found: the clip covers the content of the
    unsplit wrapper).
- Office formats and fonts (found 2026-12-05 and 2026-12-06):
  - `crates/heif/src/meta.rs` (about lines 378, 457, 473): file offsets and lengths use
    `wrapping_add`; they must use checked arithmetic.
  - The upright table of text layout uses scripts, not the UTR #50 `Vertical_Orientation`
    U/Tu that CSS `text-orientation: mixed` needs: §, ©, ±, and the arrows U+2190–21FF turn
    sideways.
  - PPTX `sldId` reads the later of `id` and `r:id` by local name; it must read `r:id` by
    namespace. PPTX bullets: when the first item is deeper, a `<ul>` is directly in a `<ul>`.
  - The DOCX renderer note marker shows the raw id and hides an id of 0 or less
    (`*id > 0`, `omnidoc/src/docx.rs`).
  - The XLSX editor DOM serializer replaces characters that XML does not allow with U+FFFD;
    notes and pivots drop them. `set_row_height` and `set_col_width` write a NaN or negative
    size.
  - The DOCTYPE refusal (`xml-unmarshal-strict`) also applies to EPUB. XML 1.0 allows a
    DOCTYPE; OPC forbids it. Check EPUB 3.3 and allow it there if the spec does. EPUB
    `has_property` uses Unicode case folding; the EPUB spec is not clear on case.
  - The paragraph that names `crates/xlsx/tests/reader.rs` (564 recorded workbooks) is stale:
    that folder does not exist.

- PDF (found 2026-12-05):
  - An Indexed index past the palette is black (check ISO 32000-1 8.6.6.3: clamp to `hival`?
    MuPDF clamps: `pixmap.c:2045`, `colorspace.c:930`). The fix is one line in
    `decode_raw_image` (`crates/raster/src/image.rs`); the test `raw_gray_and_indexed` asserts
    black for index 7.
  - Text and soft masks: the soft mask is one group for each shown string. ISO 32000-1 9.3.8:
    with the text knockout parameter `TK` true (the default), the whole text object is one
    elementary object; with `TK` false, each glyph is. `TK` is not read, and the device has no
    knockout group.
  - The colour space abbreviations (`G`, `RGB`, `CMYK`, `I`) are accepted in image XObjects
    (`image_cs_by_name`, `resolve_cs_array`); the inline path needs them in `[/I /RGB …]`
    arrays, so those must be written out in full first.
  - The PDF writer writes fixed FontBBox, Ascent, Descent, CapHeight and StemV values; the
    Serif flag is never set for a Type 1 face (bundled TeX Gyre Termes); Symbolic is decided
    from the drawn characters, not from all glyphs of the program.

- SVG (found 2026-12-06):
  - A `<style>` in an inline `<svg>` is not part of the HTML cascade.
  - `em` is fixed at 16 px. Marker `refX` percentages use the outer viewport.
  - The clip and mask memos depend on the set of elements cut during a cycle check.


Go leniency on malformed input. Owner decision, 2026-12-05: reject it. Each item becomes an
error or follows the specification:

- Done (2026-12-06, rule `xml-unmarshal-strict`): `omnidoc_xml::unmarshal`, a repeated element
  read again into one value, bytes after the root ignored, a DOCTYPE skipped.

Kept, because real files need it (owner decision, 2026-12-05):

- A zlib stream with a bad Adler-32 is decoded; the checksum is ignored, as pdf.js and MuPDF
  do, in one decode (done: rule `zlib-ignore-checksum`).
- A truncated Flate, LZW, ASCII or run-length stream gives the bytes decoded so far.

Error text (owner decision, 2026-12-05): an error message need not be the Go text. Errors become
typed Rust errors (`thiserror` enums with `source()`, `std::io::Error` kept, no Go `%q` quoting,
no rebuilt Go `os.PathError` or image decoder texts). This lands before the 2.0.0 tag, so the
new texts are the 2.0 texts (done, 2026-12-06: each library crate that can fail has its own
`thiserror` enum; `omnidoc::Error` keeps `kind()` and the cause chain; the command line prints
`error: a: b: c`).

Slow paths (done, 2026-12-06):

- A font was made again at each `Tf`. `PageResources` (`raster/src/page.rs`) now keeps the
  font of each font object (number, generation) for the page and its forms; a direct font
  dictionary is made at each use, as before. The warnings of the font
  (`omnidoc_font::new_with_warnings`) and its error are logged at each use, as when the font
  was made each time, so the logs do not change. Measured (release, 150 dpi, all pages, median
  of 3 runs of 10): `external/pdf/cropped-rotated-scaled.pdf` 39.0 → 13.6 ms,
  `external/pdf/pdflatex-4-pages.pdf` 37.0 → 35.0 ms, `external/pdf/multicolumn.pdf` 20.3 →
  18.5 ms; the 39-page PDF that the PDF writer makes of `htmldoc/index.html` (each page has the
  fonts of the whole document, and a `Tf` for each run), 72 dpi: 55.3 s → 0.41 s. All pages
  of the 949 corpus inputs, and of the PDFs that the writer makes of them, have the same pixels.
- The interpolation of a sampled function ran over the 2^m corners of all m inputs, also for
  an input with one sample. It now runs over the corners of the inputs with more than one
  sample only; the result is bit for bit the same (a size-1 input has the weight 1 exactly).
  An input count of 64 or more gave 0 corners (the shift overflowed), so the samples were not
  read; now it gives the sample (`sampled::tests`).

- **HTML render speed (owner goal, 2026-12-01).** The target is the dashboard in `~/code/upnexty`:
  Luckfox Lyra Zero W, RK3506B, 3 Cortex-A7 cores at 1.2 GHz, **armv7 32-bit**, 512 MB RAM,
  Linux (Buildroot), a static binary. It renders one 1920x480 HTML page for each frame. Figures
  from that project (2026-11-12, Go): frame 4.7 s = layout 0.57 s + raster 3.9 s + pack 0.22 s;
  172 ms on an M4 Pro; peak memory 91 MB. Thus the raster backend is 83 % of the time.
  - **Not verified, and a risk:** `fearless_simd` 1.3 (the SIMD layer of `vello_cpu`) has NEON
    code for `aarch64` only. On armv7 it uses the scalar fallback, so the benchmark that selected
    `vello_cpu` (made on arm64) does not apply to the target. Measure `raster-bench` on the board
    (`armv7-unknown-linux-musleabihf`) before more work depends on the backend.
  - Owner, 2026-12-01: the dashboard never used `RasterizePageRegion` in service (the strips
    caused a fault on the board, not examined). `NewRegion` stays not ported. For 3 cores, use
    the multi-thread mode of `vello_cpu` or strips in Rust, after a measurement.
  - Owner, 2026-12-01: the dashboard will be written again in Rust after this port, so the
    Rust library API is its interface. No Go binding is necessary.
  - `usize` is 32 bits on the target: CI needs an armv7 `cargo check`.
  - **Measured on the dashboard page (2026-12-01, host: Apple arm64, not the board).** Input: the
    test page of the dashboard (`internal/view/testdata/dashboard.html` of that project, 54 kB,
    Roboto by `@font-face`) with its 4 inline SVG elements removed, because SVG content is not
    ported yet; 1920 by 480 pixels; median of 15 frames; each frame does all the work again.

    | | parse + boxes + layout | paint + raster | frame |
    | --- | --- | --- | --- |
    | Go (`TestBenchHTMLFile`) | 5.56 ms | 84.0 ms | 89.7 ms |
    | Rust (`html-bench`), as ported | 1.4 ms | 24.6 ms | 26.0 ms |
    | Rust, with the shading change below | 1.5 ms | 9.9 ms | 11.2 ms |

    With SVG ported (2026-12-02), the full page with its 4 inline SVG elements (310 items), the
    same method:

    | | parse + boxes + layout | paint + raster | frame |
    | --- | --- | --- | --- |
    | Go | 6.29 ms | 94.7 ms | 101.0 ms |
    | Rust | 2.8 ms | 11.8 ms | 14.6 ms |

    The two renders of the full page agree: 0.47 % of the pixels differ by more than 4.

    For the page with no SVG:
    The two renders agree: 0.39 % of the pixels differ by more than 4 in a channel (limit 1 %).
    `html-bench --by-kind` gives the time of each kind of item: the 10 gradient backgrounds took
    24.9 of 25.8 ms (2.9 million samples for each frame; two radial gradients cover the page),
    the 229 glyphs 0.6 ms, the 5 shadows 0.7 ms.
  - **Shading change (no change of output).** A shading surface is the bounds of its clip, not
    the page; and the rows of a shading of 32 768 pixels or more are sampled on each core
    (`Shader` is `Sync`). The PNG of the dashboard page is byte-equal before and after, and
    `raster-bench` on the 984 recorded pages has the same result. On a batch of pages that are
    rendered in parallel, a large shading starts more threads than cores for a short time.
  - **Measured on the board (2026-12-05).** Luckfox board (`armv7l`, 3 cores, 466 MB), the
    dashboard service stopped. Full page with its SVG, 1920x480, median of 15 frames. Rust: a
    static `armv7-unknown-linux-musleabihf` build (`zig cc` as C compiler and linker,
    `-C link-self-contained=no -C target-cpu=cortex-a7`). Go: `GOARM=7`, `CGO_ENABLED=0`.

    | | parse + boxes + layout | paint + raster | frame | peak RSS |
    | --- | --- | --- | --- | --- |
    | Go (`TestBenchHTMLFile`) | 361 ms | 4010 ms | 4367 ms | 218 MB (test binary) |
    | Rust (`html-bench`) | 186 ms | 1079 ms | 1268 ms | 147 MB |

    Rust is 3.4 times faster on the board, with the scalar path of `fearless_simd`. Rust used
    161 % CPU (the shading rows on each core); Go used 111 %. The PNG from the board is equal
    to the PNG from the host (0 pixels differ). `html-bench --by-kind` on the board: the 10
    gradient backgrounds take 1026 of 1145 ms (90 %), the 229 glyphs 79 ms, the shadows 84 ms.
    The next work for speed is the gradient evaluation (see "Next candidates").
  - Next candidates, in the order of the profile: a cheaper evaluation of a radial or axial
    gradient for each row (slight variation: needs the rule of the contract); SVG content, which
    the page needs and which is not ported.
  - When the HTML leaves are ported: profile first, then optimize. Changes that do not change
    the output can go in with the port; others wait for parity. Known candidates: fonts made
    again at each text run (at each `Tf`: done, see "Slow paths"); gradients sampled for each
    device pixel; one pixmap for each group.
- Fixed (2026-12-05): the two image defects above (`raster-smask-straight`, `raster-16bit`).

- Fixed (2026-12-05): `DirLoader` with a relative base (see "DirLoader with a relative base").

- No pull request until the port is complete (owner decision, 2026-12-01). The work stays on one
  local branch with a commit for each leaf.
- Done (2026-12-06): the third-party notices of a binary release (`cargo about`): each release
  archive holds `THIRD-PARTY-LICENSES.html` (see `docs/DEPENDENCIES.md`).

- Done (2026-12-06, owner approval): `begin_group` takes the opacity, blend mode and masks, and
  `end_group` takes nothing, so a group is a native vello layer (`push_layer`). Before, each
  group was a child context of the full page, rendered and drawn into its parent as an image.
  The callers build the masks before they paint the group content. vello clips each path of the
  content with each pushed clip path, so a layer under a pushed clip applied the clip 2 times at
  its edges (errors up to 53 levels against an exact f64 reference). So `begin_group` pops the
  innermost clip path and gives it as the layer clip (vello intersects it with the clips that
  are still pushed), then pops the others; `end_group` pops the layer and pushes the clips
  again. With a mask and an opacity below 1, the opacity is multiplied into the u8 mask (mean
  bias against the reference over 20 masked groups +0.98 → +0.68 levels; one masked group with
  alpha 0.6 +0.20 → +0.06). Against the reference, a masked group is about 0.2 levels lighter
  on average than with the image draw (vello rounds the layer mask differently); groups with no
  mask are the same. pdfwrite writes a mask form into the resources of the current content;
  svgwrite still holds the group content until `end_group`, so that a group with no content
  writes nothing and the ids do not change. The PDF and SVG output of the 987 corpus inputs that
  convert is byte-identical. Corpus snapshots: 56 resvg masking, clip-path and filter inputs
  change by at most 1 level; `testdata/htmldoc/index.html` (all 76 pages at 150 dpi) is
  identical; the WPT expected failures do not change. Measured (release, median of 3, M4 Pro):
  a 2000 × 2000 SVG with 60 groups that each have a clip path, a mask and an opacity, at 96 dpi,
  2.14 → 1.30 s (same pixels within 4 levels); the 77 resvg `masking` inputs at 600 dpi, one
  process each, 2.11 → 1.82 s; all 867 resvg inputs, 7.54 → 7.60 s at 150 dpi and 38.43 →
  38.42 s at 600 dpi (process start dominates); htmldoc 1.96 → 1.94 s (no groups on its pages).
  A synthetic 1000 × 1000 scene with 100 groups of 5 paths: 81.5 → 10.5 ms (normal), 138.3 →
  43.7 ms (mixed blend modes), 127.5 → 28.6 ms (a mask on half of the groups).
- Done (2026-12-06): sample a shading only in the exact clip, not its bounding box. The raster
  device keeps each clip path that is not a rectangle on the pixel axes, and `fill_shading`
  samples only the pixels in the reach of the clip (`path_reach` in `raster/src/device.rs`:
  the pixels whose row centre is inside the path, and those within one pixel of an edge; the
  edges are flattened at 0.05 px). The layer is drawn one image pixel for each device pixel,
  with nearest sampling, so a pixel that the clip does not cover is not read; the output is the
  same. Measured (release, median of 3 runs of 20): `pdf-gen/shading-pattern.pdf` (a diamond
  filled with an axial shading pattern) 4.1 → 3.6 ms at 300 dpi, 1.1 → 1.0 ms at 150 dpi;
  `pdf-gen/shading-axial.pdf` (a rectangle clip) 5.7 → 5.7 ms; a generated 1920 × 1080 SVG
  with 60 gradient circles, rounded rectangles and triangles 31.0 → 31.3 ms at 150 dpi (an SVG
  gradient is cheap to sample; the reach costs about as much as it saves). The pages of the
  949 corpus inputs have the same pixels at 96 dpi and at 200 dpi.
- Done (2026-12-06): SVG writer memory. Each mask was a PNG of the full page (the raster backend
  does not crop it), and the markup of a page was held in memory (one `String` for the page,
  one for each open group) before it was written. Now a mask is cut to the bounds of its
  covered pixels, 2 pixels wider (`MASK_PAD`, so that a renderer that filters the image at
  another scale reads the same edge); a mask that covers nothing hides its group, as before.
  The page body is written to `out` as it is painted, and each definition just before its first
  use. The content of an open group is still held until `end_group`, because the attributes of
  the group element come at the end (see the `begin_group` item). Measured (release, median of
  3, M4 Pro): a 2000 × 2000 SVG page with 60 clipped and masked groups, peak resident 1060 MB
  before, 55 MB after; time 9.1 s before, 0.48 s after; output 3.45 MB before, 218 KB after.
  `testdata/htmldoc/index.html` (7.1 MB of SVG, no masks): 80 MB before, 67 MB after (the open
  alone: 65 MB); the time is the same within the noise. Evidence: for each of the 949 corpus
  inputs, the SVG of pages 1 to 3 rasters to the same pixels before and after, at 96 and at 137
  dpi; the masked page is the same at 50, 72, 96 and 137 dpi. The corpus SVGs are 0.04 % smaller
  in total.
- Go `TestHTMLDocShowcase` needs a loopback socket and fails in a sandbox without one.

## Verification (2026-12-01)

- `cargo test --all` with the recordings: 301 passed. Rust 1.100.1 (the toolchain was updated
  from 1.91.1, with the owner's agreement; `hayro-jbig2` 0.4 needs 1.92).
- Filter differential run: 11110 cases compared (Go: 4209 ok, 14 unsupported, 23 too large, 5234
  error, 2 panic, 1628 CCITT error). 0 differences that are not explained; 16 in the accepted
  truncated-match class. The cases include the Go traps for this package: wraparound and negative
  predictor parameters, an empty and a nil-stage chain, and each error sentinel.
- CSS (unit 3): 276 020 values compared with the Go engine, 0 differences.
- HTML (unit 3): 1319 documents compared with the Go parser, 0 differences.
- PDF end to end (unit 1): 53 PDF pages through the full Rust pipeline (parser, fonts,
  interpreter, page resources, images, shadings) against the Go recording: 17 823 Device calls,
  0 differences. JBIG2 and CCITT images are equal; the one JPEG image is equal in luma (mean
  difference under 3).
- Content differential run (unit 1, the Device op stream): Go runs its interpreter on 90 content
  streams (53 fixture pages and 34 synthetic streams that have each operator, short operand
  lists and malformed input) with resources that give fonts, forms and ExtGState values;
  18 053 Device calls. The Rust op stream is equal (coordinates to 1e-6 px), and the count of log
  messages is equal for each stream. A fault that I put in for a check (`Tz` divided by 100.5)
  was found. Images, shadings, patterns, tint transforms and soft masks have unit tests only;
  their differential test comes with the PDF half of the raster package.
- Function differential run: 278 functions compared (Go parses 224), 2974 evaluations: 2885 have
  the same bits as Go, 45 are near (1e-12), 44 are Go panics that Rust reports as a parse error
  (the sample count that wraps). 0 differences.
- PDF differential run: 1881 documents compared (50 fixtures and 1831 damaged variants; Go parses
  1279 and gives an error class for 602). 0 differences that are not explained; 1 stream in the
  accepted truncated-symbol class. The check of that class is exact: the Go length and hash must
  be those of a prefix of the Rust output.
- Differential run, unit 2: 984 pages compared. 639 are in ±4 / 0.2 %. 23 are above 1 %; they are
  not examined yet.
- Not run: the full Go suite (`go test ./...`); `golangci-lint` (the local binary is built with
  Go 1.26 and cannot read the Go 1.27 standard library; CI has its own); the new CI job itself.
