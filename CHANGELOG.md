# Changelog

Notable changes per release. From v2.0.0 omnidoc is a Rust workspace. Before v2.0.0 it was a
Go module; from v1.0.0 to v1.1.2 the exported API of its public packages (`omnidoc`, `docx`,
`xlsx`, `xls`, `pdf`, `crop`, `heif`, `resource`) was stable under semantic versioning. Only the
latest release receives fixes.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and
versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Breaking

- `omnidoc_xlsx::Sheet::cells` is a `Cells`, not a `Vec<Vec<Cell>>`. `Cells` is sparse: it
  keeps the cells of the file and one blank cell for each row style, each column style and the
  rest of the used range. Read a cell with `get(row, col)`, a row with `row(r)`, all rows with
  `iter_rows()`, and the cells of the file with `stored()`. `Cells::from_rows` builds one from
  rows. Change a cell with `get_mut(row, col)` (a blank place becomes a cell of its own), add
  one with `insert`, shrink the range with `truncate`, and change each kept cell with
  `cells_mut()`; read the blank cells with `row_blanks()`, `col_blanks()` and
  `default_blank()`. The JSON form (feature `serde`) is the same dense array of rows as before.
  `File::apply_workbook` writes a blank place of the model only where the file has a cell. It
  writes the blank cell of a column as the column style, and logs a WARN for a row blank cell
  that `row_styles` does not give and for a default blank cell with a style other than xf 0.
- `omnidoc_xls::Error::GridTooLarge` has a third field, `limit`. The xls reader no longer gives
  it: the omnidoc open gives it when the sheets pass `OpenOptions::sheet_cell_budget`.
- `omnidoc_layout_css::Fragment::children` is a `VecDeque<FragId>`, not a `Vec<FragId>`.
- `omnidoc_layout::ImageItem::img` is an `Arc<Image>`, not an `Arc<Pixmap>`, and
  `omnidoc_layout::BackgroundImageItem::img`, `omnidoc_layout_css::ImageContent::img` and
  `omnidoc_layout_css::BackgroundImageContent::img` are an `Option<Arc<Image>>`, not an
  `Option<Arc<Pixmap>>`. Read the pixels with `Image::pixels()`.
- `omnidoc_raster::Options` has a new public field, `jbig2_dictionary_bytes`; a struct literal
  of it needs the field (or `..Default::default()`). `omnidoc_layout_css::ReplacedContent` has a
  new public field, `lazy_src`, and its equality (and that of `BoxNode`) compares a lazy `src`
  by identity.
- `omnidoc_content::TextGlyph` has a new public field, `rotation: u8`: the direction of the
  baseline to the nearest quarter turn (0 to the right, 1 down, 2 to the left, 3 up). A struct
  literal of `TextGlyph` must set it; use 0 for upright text.

### Added

- `omnidoc::ErrorKind::TooLarge`: the input or the output passes a size limit or a budget of
  the options (the sheet cell budget of an XLSX, XLS, CSV or TSV, the pixel limit of a page, a crop limit,
  an SVGZ, ODF, PDF stream or response body over its cap, a HEIF image over the size limits, a
  package that a ZIP archive cannot hold). These errors were `ErrorKind::Other`, so a host had to
  walk `source()` to tell them from a corrupt file. Also `omnidoc_pdf::Error::is_too_large` and
  `omnidoc_resource::LoadError::is_too_large`.
- `omnidoc_layout::Image` (the size of an image and its pixels, decoded on the first call of
  `pixels()`) and `omnidoc_layout::DecodeImage`.
- `omnidoc_xlsx::Cells` (see Breaking) and `omnidoc_xlsx::Cell::styled`, an empty cell of a
  style that shares the `Arc<Style>`.
- `omnidoc_xlsx::SheetEdit::set_col_style` and `clear_col_style`.
- `omnidoc_render::GlyphFace::outline_shared`: the outline of a glyph as an `Arc<Path>`. The
  default makes a new `Arc`; `omnidoc_font::Face` gives the outline that it keeps.
- `OpenOptions::sheet_cell_budget`: the most cells that the sheets of an XLSX, XLS, CSV or TSV
  input may lay out, summed over the sheets. The default is `omnidoc_xlsx::MAX_GRID_CELLS` (2^23).
- `omnidoc_xlsx::Error::GridTooLarge { rows, cols, limit }` and `omnidoc_xlsx::MAX_GRID_CELLS`.
- `OpenOptions::jbig2_dictionary_bytes` (default `omnidoc_raster::JBIG2_DICTIONARY_BYTES`, 32
  MiB): the bytes that a JBIG2 image of a PDF may hold for its dictionaries past four page
  bitmaps, for the structure and for the raster pages. `omnidoc_raster::Options` has
  `jbig2_dictionary_bytes` and `PageResources` has `with_jbig2_dictionary_bytes`.
- `OpenOptions::image_pixel_limit`: the most pixels (declared `/Width` x `/Height`) of an image
  of the structure of a PDF input; an image over it is dropped with a warning, before any
  decode. The default is 2^27, the pixel cap of the image decoders.
- `Document::decode_images`: decodes and encodes the images of the structure of a PDF now, and
  gives how many decoded.
- `omnidoc_layout_css::LazySrc` and `ReplacedContent::lazy_src`, `src` and `has_src`: a `src`
  made when a reader first asks for it. `omnidoc_content::Resources::image_size` (default
  `None`): the declared size of an image XObject.
- `omnidoc_xlsx::Error::StaleIndex`, in place of a panic on a stored XML child position. The
  editor does not give it for any input. `omnidoc_zip::OwnedArchive` implements `Default` (an
  archive with no entries).
- `omnidoc_font::Face::load_sfnt_vec` (a face that keeps the bytes of an SFNT with no copy) and
  `omnidoc_font::Face::sfnt_family_name` (the family name from the `name` table only).
- `OpenOptions::installed_font_budget`: the most bytes of installed font files that an HTML
  document may load. A file that does not fit is skipped with a log line, as if its family were
  not installed. The default is `omnidoc_layout_font::DEFAULT_PROVIDER_BUDGET` (512 MiB), set on
  a `FaceCache` with `FaceCache::set_provider_budget`. The skip is logged one time for each file.
- `SystemFontProvider::locate(family, bold, italic)` gives the file of a family and style
  (`Located::Found(FontId { path, index, len })`) with no read. The face cache reads each located
  file one time for a document, and does not read a file over the budget: Apple Color Emoji was
  read up to 8 times (once for each family name and style), each a 192 MB buffer under the cache
  lock. The default is `Located::Unknown`, so a provider of an application keeps working, with
  a read for each lookup.

### Changed

- The images of the structure of a PDF are decoded and encoded when a writer first asks for
  them, not when the structure is made. A writer that drops images (plain text, CSV, TSV, XLSX)
  does not decode them. An image that does not decode is then left out by the writer (no
  `src`), where before it was not in the structure. Plain text with `image_dir` no longer
  writes image files: their references are not in the text.
- Breaking, kind only: a crop over a size limit (`crop::MAX_OUTPUT_PIXELS`,
  `crop::MAX_SALIENCY_PIXELS`) is `ErrorKind::TooLarge`, no longer `ErrorKind::InvalidSize`.
  A response body over the limit of `Document::open_url` is `ErrorKind::TooLarge`, no longer
  `ErrorKind::NotFound`.
- Breaking, kind only: an HTML tree with more than 512 open elements is
  `ErrorKind::TooDeeplyNested`, no longer `ErrorKind::Other`. So is a PDF whose objects or
  page tree nest past the reader limits (`omnidoc_pdf::Error::is_too_deep`).
- The `omnidoc_xlsx` crate has no `expect` and no `unreachable!` on a production path. No public
  function changed its signature. `File::new` makes the blank workbook from its parts with no
  archive round trip, so the entries of its saved package are in name order.
- The XLSX and XLS readers have no cap on a used range. A sheet of one cell at XFD1048576 opens
  as one cell; the omnidoc open of it fails with `GridTooLarge` under the default budget.
- The XLSX reader reads a `<col>` width that is the default column width of the sheet and has
  no `customWidth` as no width: it is not in `Sheet::col_widths`. A `<col>` that the editor
  writes for a column style, a hidden column or a cleared width has the default width with no
  `customWidth`; before, a column style and a cleared width had no width.
- The size of an `<img>` or a background image comes from the header of its file, and the
  pixels decode on the first paint. An image whose header gives more than 2^27 pixels lays out
  as an image that failed to load, and `omnidoc_layout_css::decode_image_bytes` gives an error
  for it.
- An image is a PNG in its smallest exact form: 1-bit gray for black and white, 8-bit gray, RGB
  or RGBA. This applies to the data URI of an extracted image in the Markdown and HTML output,
  to the images of the SVG writer, and to the PNG that the DOCX, PPTX, EPUB and RTF writers make
  of a WebP or HEIC image (and of a GIF for RTF only; the other three keep a GIF as it is). Before, each was 8-bit RGB or RGBA. An extracted black-and-white
  image (a JBIG2 or CCITT scan) has no JPEG trial, and a gray one has a gray (L8) JPEG trial.
  The pixels of a PNG do not change.
- The PDF writer does not embed the colour and bitmap tables of a font (`sbix`, `CBDT`, `CBLC`,
  `COLR`, `CPAL`, `SVG `, `EBDT`, `EBLC`, `EBSC`, `bdat`, `bloc`, and `bhed` beside a `head`).
  A PDF reader draws only the outlines of an embedded font, and the writer draws a colour glyph
  as an image or as outlines. A PDF of 100 emoji of Apple Color Emoji was 188 MB; it is 250 KB.
  The face of a collection is built one time from its tables, with no colour table.
- The PDF writer writes one image object for equal images: a colour glyph (an emoji) is an
  image, and the same emoji on each line and each page refers to one object. A paragraph of
  5,000 emoji was a 7.8 MB PDF; it is 115 KB. The writer keeps up to 32 MiB of written images
  to find an equal one; an image after that budget is written again for each page.
- The PDF writer decodes and encodes the image of a colour glyph one time for a document (by
  face, glyph and size), not at each draw; up to 32 MiB of encoded glyph images are kept. The
  new `Device::draw_glyph_image` gives a backend the key of the image; its default decodes at
  each draw, as before.
- An emoji in a PDF that omnidoc writes is text again: a colour glyph (COLR layers, or an sbix
  or CBDT image) is also written as text in render mode 3 (not seen) over the image, through
  the embedded font, so that copy, search and text extraction give the emoji. The ToUnicode map
  gives the whole cluster (a ZWJ sequence, a flag, a skin tone, U+FE0F). A font with bitmaps and
  no outlines (Noto Color Emoji, CBDT) is embedded with empty glyphs for that. The new
  `Device::draw_hidden_glyph` carries the glyph; its default does nothing. The pixels do not
  change.

### Fixed

- The JSON form of the xlsx model did not read when the build had the feature
  `arbitrary_precision` of `serde_json` on: that feature gives a number to a float field as a
  one-key map, and each float field refused it (the first was `defaultFont.size`). A float field
  now takes that map, and only the text of a JSON number in it.
- The XLSX editor takes only `sheet` elements of `<sheets>` as sheets: another element with a
  `name` no longer hides the sheet of that name. `File::delete_sheet` refuses to leave a
  workbook with no visible sheet, which includes the only sheet when it is hidden
  (`Error::LastVisibleSheet`).
- The XLSX editor removes every repeated `tabColor`, `autoFilter`, `hyperlinks` element and
  every filter-database name of a sheet when it clears or replaces them, not only the first.
  The same holds for `mergeCells`, a `pane` of a frozen view, `pivotCaches`, and the
  `definedNames` container that `set_defined_names` replaces.
- The text of a PDF kept only the first character of a `/ToUnicode` code that maps to more
  than one: a ligature `ff` or `fi` gave `f` ("diference" in `pdflatex-4-pages.pdf`), and an
  emoji sequence gave its first code point. Each character is now in the text, in the extent of
  the glyph along its baseline. `omnidoc_content::Glyph` has the new field `more_runes` (a
  breaking change for a `GlyphSource` outside omnidoc). A map holds at most 1M characters past
  the first of its codes, and the glyphs of a content stream give at most 64K; past either a code
  gives its first character, with one log line. The text of an `/ActualText` span of turned text
  is now split along its baseline, not along the page x axis.
- An emoji sequence (a ZWJ sequence, a flag, a skin tone, a keycap, an emoji with U+FE0F) with
  no font family set took a font for each character, so a family drew as three emoji and a flag
  as two letters, and the joiners were lost from the text. The font fallback now chooses one font
  for the whole grapheme cluster and shapes it there, so the sequence is the one glyph of its
  font. A text font with the first character (DejaVu Sans has U+1F44D) does not keep a sequence
  from the emoji fonts, and with U+FE0F an author colour emoji font comes before them.
- The shaper output was read in work of the square of the glyph count, for each Arabic run.

- A colour bitmap glyph (sbix, CBDT) was drawn upside down. It is upright
  (`htmldoc/index.html` page 1 changes in its bitmap emoji row). It also turns with its glyph in
  vertical writing; it stayed upright and off the line.
- `omnidoc_font::build_sfnt` (the subset and the fonts that the PDF writer embeds) kept the
  `head.checkSumAdjustment` of the source font. It is computed for the new file.
- The table directory of a collection face did not check the sums of its 32-bit offsets, which
  can wrap on a 32-bit target.
- A float or a positioned box just above the page split of a table with a repeated header went
  to the next page.
- A CIDFontType0 font with a `/CIDToGIDMap` stream used the stream, and not the charset of its
  CFF program, for its glyphs. The map is for a CIDFontType2 font only.
- A CIDFontType0 font with a CID-keyed CFF program and no `/CIDToGIDMap` used the CID as the
  glyph id. The charset of the CFF program now gives the glyph of each CID (ISO 32000-1,
  9.7.4.2), for a bare CFF and for the CFF table of an OpenType file.
- A float or a positioned box of the last page of text also painted on the pages of notes only
  that hold the rest of a long footnote.
- A JBIG2 image with damaged symbol data could make the decoder read 2^32 empty height classes
  (28 s for a 9 KB PDF). `hayro-jbig2` is 0.5, which stops at as many empty height classes as
  new symbols, and the decode of a JBIG2 image has a work budget: 64 units (about one decoded
  pixel each) for each pixel of the image, at least 2^26, and an allowance for the checks of
  the decoder at each row (one for each row of the image, or one for each 1024 pixels if more,
  at most 16 for each row) and segment (4096). Over the budget the image fails to decode with a
  warning.
- A JBIG2 image whose symbol dictionary went on past the end of its data decoded symbols of 2.8
  billion pixels for a page of 8.4 million (a 6 KB PDF, 37 s in the fuzz build, 500 MB). The
  decoder may now hold at most four page bitmaps and 32 MiB more at once in the decode of the
  page, and the same in the decode of its `/JBIG2Globals` (`memory_limit` of `hayro-jbig2`,
  which was 1 GiB); over it the image fails to decode with a warning. A page
  bitmap counts at most as that of the largest image (2^27 pixels), so a declared size cannot
  take the limit past 96 MiB.
- The CSV and TSV readers pad each row to the widest row, and each place is a bordered cell of
  the layout, but no budget counted them: a 30 KB TSV with one row of 47 fields laid out 24 800
  cells (11 s in the fuzz build), and a ragged CSV of 400 KB padded 10^10 places before any
  check. The padded table now counts against `OpenOptions::sheet_cell_budget`, checked before
  the padding; over it the open fails with "read CSV" (or "read TSV"), whose source is
  `omnidoc_xlsx::Error::GridTooLarge`.
- An image converted to an image (WebP to JPEG, PNG to WebP, and so on) was 2.083x too large
  (150 dpi on a page of one point for each pixel; 150/72). It now has the pixel size of the
  source when the caller sets no `dpi` (or one that is not above 0) and no largest raster. A
  lossless target (PNG, WebP) keeps the pixels and the alpha of the source, each pixel exact;
  before, the raster was on opaque white. A JPEG output still has the white page. New:
  `Document::image_pixels` and `image_pixels_pages` give the pixels that `write_image` encodes;
  the CLI uses them. A `page_size` of the caller (the CLI default is US Letter) no longer applies
  to an image input: the image is one page of its own size. This also changes an image to PDF
  through the CLI, which had a Letter page. The CLI no longer sets 150 dpi itself; the library
  default (150 dpi, or 72 dpi for an image input) applies.
- The PDF structure extraction read letter-spaced text (a gap of more than 0.15 em after each
  glyph) one letter at a time: "S p a c e d". The letter-spacing of a line is now subtracted
  from each gap before the word-gap test. A line has letter-spacing only when more than half of
  its gaps, and at least 3, are equal to its smallest gap, so the tokens of a formula with gaps
  of two widths (`a + b = c`) stay words.
- The PDF structure extraction read turned text (Latin text in vertical writing, a rotated page
  or table) one or two letters for each line: "V er ti ca l". Each glyph is now turned back by
  the direction of its baseline before the line grouping, and the ruling lines turn with the
  text of the page, so a rotated table keeps its text in its cells.
- The PDF structure extraction measured a word gap in the size of the first glyph of the word,
  so after a large word the spaces of the smaller text that followed were lost ("Bigandmore").
  The gap is measured in the smaller size of the two glyphs at it.
- The PDF structure extraction ignored `/ActualText` and logged `BDC` and `EMC` as unsupported
  operators. The text of a marked-content sequence with an `/ActualText` is that text. An
  `/ActualText` gives at most 1024 characters and the spans of a page at most 65536, so a small
  file cannot make a very large text; a form ends only the sequences that it opens.
- The PDF writer gave Arabic garbled text: the bundled Naskh face draws the dots of a letter as
  glyphs of their own, on a tooth that several letters share, and the ToUnicode CMap mapped
  each glyph, not each letter ("مرح ب�ا" for "مرحبا"). A cluster whose codes do not give its
  characters is now written with `/ActualText`, and omnidoc and `pdftotext` extract the
  logical text.

### Performance

- A PDF written as plain text no longer decodes its images and encodes them as PNG data URIs
  that the text writer drops (a 9 KB PDF that declared a 74.5 Mpx image: 0.27 s natively, 16 s
  in the fuzz build, for no output).
- The PDF writer wrote each glyph in a text object of its own (`BT`, `Tf`, `Tm`, `Tj`, `ET`). The
  glyphs that follow one another with the same alpha and blend mode now share one text object,
  and the glyphs of a baseline are one `TJ` array whose adjustments put each glyph at its
  laid-out position; a glyph less than one em off the baseline (an Arabic dot) gets a text
  rise. For a 61 KB Markdown file the page content is 0.30 MB, not 3.1 MB
  (68 KB, not 337 KB, compressed), and the PDF is 443 KB, not 712 KB. The glyph positions and
  the extracted text do not change.
- The search for a line break in an unbreakable (`nowrap`) run was quadratic in the glyphs of
  the run. It is linear.
- A long grapheme cluster (a letter with many combining marks) was walked again for each of its
  glyphs under `overflow-wrap` or `word-break`. The cluster starts of a line are found once.
- The glyph name of a character walked the whole name table for each glyph of a text with a
  bundled face. It is a binary search.
- The SVG writer decoded the outline of each glyph and wrote it as path data again to find its
  definition. A glyph that is drawn again is found by its shared outline; the output is the same.
- The raster device (PNG, JPEG and WebP output) and the outline glyphs of the PDF writer decoded
  the outline of a glyph again for each draw. They use the outline that the face keeps.
- The colour of each pixel of a 1-bit image was converted one at a time with floating point. It
  comes from a table of the sample values. The JBIG2 decoder skips white runs as a whole.
- The page split of a long table is linear in its rows, with or without a repeated header, and
  does not search every band for each cell.
- The XLSX and XLS readers made a padding cell, with a new style that was dropped at once, for
  each blank place of the used range of a sheet. A sheet keeps the cells of the file (see
  `Cells` under Breaking), and a blank cell shares the style of its row or column.
- An HTML paragraph of emoji used about 770 MB of memory to render to PNG and 1.1 GB to convert
  to PDF, for 100 emoji or for 5,000. The emoji font of the system (Apple Color Emoji, 192 MB)
  was held three times by its face (the program, the shaper and the `sbix` table each had a
  copy), and loading it read the whole collection, copied the face out, and parsed it one more
  time to check its family name. A face now holds the font file once, the colour tables are
  ranges of it, a collection face is read table by table, and the family check reads only the
  `name` table. The face cache keeps one face for each file of the font provider, so a family
  with one file in four styles, or found by name and as a fallback, is one face. The PDF writer
  copied the font two more times to embed it whole (see Changed). Now the same paragraph uses
  about 225 MB to render and 200 MB to convert; most of it is the one copy of the font.

## [2.0.0] — 2026-12-05

A Rust workspace replaces the Go module. The record of the port is in
`docs/port/PORTING.md` and `docs/port/PARITY-CONTRACT.md`.

### Breaking

- The Go module `github.com/nathanstitt/omnidoc` is deleted. Users of the Go module lose the
  library. There is no Go binding and no cgo binding. The Rust library is the crate `omnidoc`
  (`crates/omnidoc`).
- Not ported, by owner decision:
  - Region rendering: Go `Document.RasterizePageRegion`, `ErrRegionUnsupported`,
    `raster.NewRegion` and `WriteBounds`.
  - Cancellation by context. The Rust API has no context, token or deadline. The HTTP loader
    keeps the time limit of 30 s for each request.

### Changed

- The command `omnidoc` (crate `omnidoc-cli`) keeps its commands: `convert`, `rasterize`,
  `version` and `help`, with the same flag names, defaults, meanings and exit codes. The first
  line of the usage is now "omnidoc - pure-Rust document toolkit".
- The flags of `convert` and `rasterize` are parsed by `clap`. **The flag syntax changes**:
  - A long flag takes two dashes: `--dpi 72`, not `-dpi 72`. A long flag with one dash is an
    error that names the two-dash form. `-v` (convert) and `-h` stay one letter with one dash.
    `-help` is removed; use `-h` or `--help`.
  - A bool flag takes no value: `--print=false` is an error; leave the flag out.
  - Numbers are decimal: `0x10`, `0o17`, `0b101` and `1_000` are errors, and `010` is 10 (Go
    `flag` read it as octal 8). A float flag must be finite (`inf` and `NaN` are errors).
  - A value that starts with `-` and is not a number needs `=`: `--title=-draft`.
  - `convert --verbose` is the long form of `-v` (`--v` still works).
  - The help is the `clap` layout (`omnidoc convert -h`), and the text of a flag error is the
    `clap` text. The help goes to stderr with exit code 0; a flag error has exit code 1.
- The release archives are built by cargo-dist for Linux, macOS and Windows, on x86_64 and
  aarch64.
- The HTTP(S) loader uses `ureq` with `rustls`. The TLS roots are the Mozilla roots
  (`webpki-roots`), not the roots of the operating system. A proxy must be an HTTP proxy.
- `omnidoc_render::Device`: `begin_group` takes the opacity, blend mode, clip mask and soft
  mask, and `end_group` takes no arguments. A caller builds the masks before it paints the group
  content. The raster backend draws a group as a native `vello_cpu` layer, not as a child image
  of the full page.
- Speed: groups (SVG opacity, clip-path, mask and filter results, PDF transparency groups and
  soft masks) render faster: a 2000 × 2000 SVG with 60 clipped, masked, translucent groups
  rasterizes in 1.30 s, not 2.14 s.
- Speed: on the armv7 dashboard board (Luckfox, 3 cores), one HTML frame (1920 × 480, with its
  SVG) takes 1268 ms in Rust and 4367 ms in Go. Peak memory is 147 MB in Rust and 218 MB in Go.
- Logging goes through the `tracing` crate. The Go `Logf` callbacks are removed
  (`OpenOptions::logf` and the `logf` fields of the options). Each degradation is a WARN event
  with the Go message; the caller installs a subscriber to see it. Each call that works on a
  document opens a span (`omnidoc.open`, `omnidoc.rasterize`, `omnidoc.rasterize_pages`,
  `omnidoc.write`, `omnidoc.convert`) with fields such as the format and the page. The worker
  threads of a call carry the dispatcher and the span of the caller
  (`omnidoc_render::TraceContext`).
- `omnidoc convert -v` reports the degradations of all the stages (the open, the render and
  the writer), not only those of the open. The text lines are unchanged.
- Errors are typed, and the error texts are not the Go texts (owner decision, 2026-12-05). Each
  library crate that can fail has its own `thiserror` enum, with its data in the variants and
  the cause in `source()`. A text is short and lower case, and does not repeat the text of its
  cause. Changes to the public API:
  - `omnidoc::Error` keeps `kind()`, and its `source()` gives the cause. It is no longer
    `Clone`, `PartialEq` or `Eq`. `ErrorKind` is `#[non_exhaustive]`. Match on `kind()`, not
    on the text.
  - `omnidoc_docx`: `ErrorKind` is removed and `Error` is an enum; `Document::open` and
    `Document::save` return `Error`, not `std::io::Error`.
  - `omnidoc_raster::RasterError`, `omnidoc_xml::XmlError`, `omnidoc_xml::NumError`, the
    PDF function error and `omnidoc_font::InvalidWoff` are enums, not structs that hold a
    text.
  - New error types: `omnidoc_pdf::{Malformed, Encryption, FilterSite}`, `omnidoc_cfb::Corrupt`,
    `omnidoc_xls::Corrupt`, `omnidoc_filter::{StageError, CcittError}`,
    `omnidoc_xlsx::{BadRef, NotXlsx}`, `omnidoc_pdfwrite::Error`,
    `omnidoc_layout_css::ImageError`, `omnidoc_resource::{FetchError, Transport, DataUrlError,
    CgiProxy}` and `omnidoc_resource::url::{ParseError, ParseErrorKind, AddrError}`. The variants
    of the error enums of `zip`, `xlsx`, `xls`, `svg`, `heif` and `hevc` changed.
  - Functions that returned `Result<_, String>` return the typed error:
    `omnidoc_layout_css::decode_image_bytes`, `omnidoc_resource::url::{parse, parse_addr}`,
    `Url::set_path` and `ProxyFunc::proxy_for`.
  - The Go `os.PathError` texts are removed. `omnidoc_render::ErrorChain` writes an error and
    its causes as `a: b: c`.
  - Error and log texts quote a value with Rust `{:?}`, not with the Go `%q` form (for
    example `"\u{5}"`, not `"\x05"`). A page number of `--pages` that does not parse gives
    the Rust parse error text, not the `strconv.Atoi` text.
- The crate `omnidoc-gostd` is removed. Its public items moved:
  - `url` (`Url`, `Userinfo`, `parse`, `parse_addr` and the errors) to
    `omnidoc_resource::url`. `Url::string()` and `Userinfo::string()` are replaced by
    `Display`.
  - `path` (`clean`, `join`, `dir`, `base`, `ext`) to `omnidoc_zip::path`.
  - `ErrorChain` to `omnidoc_render::ErrorChain`.
  - `time::Time` to `omnidoc_xlsx::DateTime`; `date(...)` is `DateTime::new(...)`.
    `time::parse_date` is private to `omnidoc-xlsx`.
  - `sniff::detect_content_type` is private to `omnidoc`.
  - `parse_float`, `parse_float_lossy` and `format_g` to `omnidoc_xml::number` as
    `parse_float`, `parse_float_or_inf` and `format_g`.
  - `to_lower`, `to_upper` and `equal_fold` to `omnidoc_xml::case`.
  - `atoi`, `atoi_go`, `format_f`, `quote` and `quote_bytes` are removed: use `str::parse`,
    `{}` and `{:?}`.
  - The command line writes `error: a: b: c` (the error and each cause) in place of
    `omnidoc: <text>`. The exit codes are unchanged.
- `omnidoc_resource::HttpLoader` owns its proxy settings and its connections; there is no
  process-wide proxy or connection pool. `HttpLoader::new` reads the proxy environment
  variables when it is called (Go read them one time for each process);
  `HttpLoader::with_proxy` takes a `ProxyConfig`. A clone shares the connections.
  `HttpLoader::max_bytes` is `Option<u64>` (`None` is `DEFAULT_MAX_BYTES`, not 0 or less);
  `DEFAULT_MAX_BYTES` and `LoadError::TooLarge::limit` are `u64`.
- An option that is not set is `None`, not 0, -1 or an empty string:
  - `RasterOptions`: `dpi: Option<f64>` (150 if `None`; with a largest raster, `None` lets
    the page fill it), `workers: Option<NonZeroUsize>` (the number of processors if `None`),
    `max_width_px` and `max_height_px: Option<NonZeroU32>` (no limit if `None`).
  - `PdfOptions`: `page_width_pt`, `page_height_pt` and `margin_pt: Option<f64>` (the margin is
    36 if `None`, and `Some(0.0)` is no margin), `title: Option<String>`,
    `workers: Option<NonZeroUsize>`. `DocxOptions` and `RtfOptions`: the page size and the
    margin are `Option<f64>` (the margin is 72 if `None`). `PptxOptions`: the slide size is
    `Option<f64>`.
  - `SvgOptions`: `scale: Option<f64>`, `title: Option<String>`. `ImageOptions::quality` is
    `Option<u8>` (90 if `None`; a value outside 1–100 is clamped). `MarkdownOptions`:
    `max_bytes: Option<usize>`. `MarkdownOptions` and `HtmlWriteOptions`: `image_dir` and
    `image_ref` are `Option<String>`. `EpubOptions::title` is `Option<String>`.
  - `omnidoc_raster::Options::dpi` is `Option<f64>`; `omnidoc_content::Options::max_ops` is
    `Option<usize>`; `omnidoc_pdfwrite::Options`: `page_width_pt` and `page_height_pt` are
    `Option<f64>`, `title` is `Option<String>`, `workers` is `Option<NonZeroUsize>`.
- `omnidoc_layout_css::BoxNode::heading_lvl` is `Option<u8>` (`None` for a box that is not a
  heading, not 0). `BoxNode::heading_level()` gives the level when it is 1 to 6.
- `omnidoc_docx`: `TableProps::width` is `Option<TableWidth>` (`TableWidth::Dxa` or
  `TableWidth::Pct`) in place of `width_dxa` and `width_pct` with 0 for not set;
  `CellProps::width_dxa` is `Option<Twips>`; `NumInstance::abstract_id` is `Option<i64>`, not
  -1. A `w:num` with no `w:abstractNumId` is written without one (it was written with -1).
- Crates with one user and no use alone are modules of that user:
  - `omnidoc-function` is the private module `function` of `omnidoc-raster`. Its items
    (`Function`, `Error`) are no longer public.
  - `omnidoc-svgwrite` is the private module `svgwrite` of `omnidoc`. `SvgDevice`,
    `Options` and `format_coord` are no longer public; `Document::write_svg` and `SvgOptions`
    are the API of the SVG output.
- Items that no other crate uses are `pub(crate)` or private. Removed from the public API of
  the engine crates (the API of the `omnidoc`, `omnidoc-xlsx`, `omnidoc-docx` and
  `omnidoc-xls` crates does not change):
  - `omnidoc_font`: `Program`, `ColorBitmap`, `ColorLayer`, `standard::script_fallback`,
    `Face::notdef_glyph`; `Face::v_metrics` is removed (no user).
  - `omnidoc_hevc`: `split_annex_b`, `Frame::y_at` and `Frame::c_at` are removed (no user).
  - `omnidoc_render`: `SeparableBlend`, `NonSeparableBlend`.
  - `omnidoc_xml`: `Escape::XML_TEXT`, `Escape::XML_ATTR`, `Escape::ETREE` (now `DOM`; use
    `escape::text` and `escape::attr`), `dom::Element::full_tag`.
  - `omnidoc_pdf`: `Reference`, `Document::parse_with_limit`.
  - `omnidoc_content`: `TintFn`.
  - `omnidoc_svg_filter`: `MAX_BLUR_STD_DEVIATION`.
  - `omnidoc_css`: the exports `BackgroundLayer`, `BackgroundPos`, `BackgroundRepeat`,
    `BackgroundSize`, `BgList`, `BoxShadow`, `CustomProps`, `is_custom_property`,
    `RadialExtent`, `RadialShape`, `ResolvedStop`, `TrackList`, `Import`, `MarginBoxRule`,
    `PagePseudo`, `PageRule`, `UsedMarginBox`, `UnsupportedSelector`, `StringSetEntry` and
    `Length::ZERO` (the fields of `ComputedStyle` and `Stylesheet` keep their types);
    `Stylesheet::rules_for_media` is removed (no user).
  - `omnidoc_inline`: `ELLIPSIS`, `QUARTER_TURN`, `cluster_start`, `upright_in_vertical` and
    the `lead_edge_pt`, `trail_edge_pt` and `edge_pt` methods of `InlineBoxStyle`.
  - `omnidoc_layout_css`: the exports `PositionKind`, `INLINE_SVG_ATTR`, `BoxTree`,
    `ControlContent`, `BackgroundImageContent`, `BorderEdge`, `FragId`, `Frags`,
    `GlyphFragment`, `ImageContent`, `LineFragment`, `PositionedInfo`, `ShadowSpec` and
    `VectorContent` (the fields of `BoxNode` and `Fragment` keep their types),
    `Engine::layout_tree` and `BoxKind::is_inline_level`.
  - `omnidoc_svg`: the module `index` (`DocIndex`); `geom::{parse_path_data, shape_path,
    parse_number_list, parse_angle, ViewBox, PX_PER_IN}`; `doc::{SVG_NS, MAX_ELEMENT_DEPTH,
    ElId}`, `Element::is_svg`, `Document::ROOT`; `cascade::{PRESENTATION_ATTRS, CssNode}`;
    `style::DEFAULT_FONT_SIZE_PT`, the `Style` methods `fill_rgba`, `stroke_rgba`,
    `wants_viewport_clip`, `rebase_decorations` and `reset_baselines`; `scene::StopRamp`. The
    `Style` methods `fill_server`, `stroke_server` and `with_opacity` are removed (no user).
- `omnidoc_layout::BgSizeKind::Explicit` holds the size: `Explicit { w, h }`, each
  `Option<f64>` (`None` is `auto`). The `size_w` and `size_h` fields of
  `omnidoc_layout::BackgroundImageItem` and `omnidoc_layout_css::BackgroundImageContent`, where
  0 or less was `auto`, are removed. `BgSizeKind` is no longer `Eq`.
- The PDF writer writes each page to the output when it is painted, not the whole file at the
  end. The painters stay at most two pages for each thread ahead of the writer. The objects of
  the file are in the order that they are written (the page tree is last); each object is the
  same. A 535-page document (2.2 MB of HTML) needs 709 MB of resident memory, not 1013 MB (the
  laid-out document alone is 660 MB), and is written in 14.1 s, not 16.6 s.
- The SVG writer writes the markup to the output while the page is painted; only the content
  of an open group waits for the end of the group. A definition comes just before its first
  use (a glyph outline in a `<defs>`; a `<clipPath>`, `<mask>` or gradient where it is), not in
  one `<defs>` at the start. A mask image holds only the part of the mask that covers
  something (with 2 pixels of margin), not the whole page. On an SVG page of 2000 × 2000 with
  60 clipped and masked groups: 55 MB of resident memory, not 1060 MB; 0.48 s, not 9.1 s;
  218 KB of output, not 3.5 MB. After a paint error, the output holds the start of the
  document.
- A PDF font is made one time for each page, not at each `Tf`; the log is the same. A page of
  `cropped-rotated-scaled.pdf` rasters in 13.6 ms, not 39.0 ms; a 39-page PDF with large
  embedded fonts in 0.41 s, not 55.3 s. A sampled function interpolates only over its inputs
  with more than one sample (it took 2^m steps for m inputs). With 64 or more inputs, it now
  reads its samples (it gave the lowest decode value).
- A shading under a clip that is not a rectangle is sampled only near and inside the clip, not
  in all of its bounds; the pixels do not change. `shading-pattern.pdf` at 300 dpi: 3.6 ms,
  not 4.1 ms.

### Added

- `omnidoc convert --log-format json`: with `-v`, one JSON object for each degradation, with
  its level, target, fields and spans. The default is `text`.

- **Legacy Excel `.xls` input** (`crates/xls`, `Format::Xls`). `omnidoc_xls::open` and
  `open_bytes` read BIFF8 (Excel 97–2003) and BIFF5/BIFF7 (Excel 5.0/95) workbooks into the
  same `Workbook` model that `crates/xlsx` returns. `detect_format` recognizes a compound file
  with a `Workbook` or `Book` stream, and every output format converts from it. Errors:
  `Error::NotXls`, `Error::Encrypted`, `Error::UnsupportedVersion` (BIFF2–4), `Error::Corrupt`,
  `Error::TooLarge`. This feature was not released in Go.
- `omnidoc_xlsx::default_col_width_for`, the default column width for a base width and a
  default font.
- `Format::from_mime("application/vnd.ms-excel")` returns `Format::Xls`.

### Fixed

The port does not copy these Go defects. Each has a named rule in `docs/port/PORTING.md`:

- Resource loader: `dir-relative-base` (a relative base such as `.` loaded no resources, so a
  document opened by a relative path had no fonts, images or style sheets).
- HTTP loader: `redirect-auth-same-origin`, `transport-url-dropped`.
- System fonts: `os-fonts-with-dir` (an HTML, Markdown or DOCX file did not find the installed
  fonts, and `--bundled-fonts` had no effect).
- PDF writer: `pdf-image-straight`, `pdf-shading-flip`, `pdf-text-alpha`,
  `pdf-group-alpha-shading`, `pdf-mask-alpha`, `pdf-form-fonts`, `pdf-blank-page`,
  `pdf-band-clip`, `pdf-font-model`, `pdf-empty-clip`, `pdf-balance`, `pdf-empty-image`.
- PDF structure extraction: `extract-line-grouping`.
- Structure writers: `plain-text`, `cell-image-export`, `rtf-cell-blocks`, `docx-data-uri`,
  `xml-chars`, `xlsx-non-finite`, `xlsx-overlap`, `xlsx-sheet-names`, `pptx-cell-image`,
  `pptx-overlap`, `pptx-cell-blocks`, `huge-image-size`.
- Command line: `crop-size-strict`, `output-pattern`.

`docs/port/PORTING.md` also lists the Go defects that the port does not reproduce in the
rasterizer, the filters and the RTF, DOCX and PPTX readers.

The port first copied these Go defects; they are fixed after the port (`docs/port/PORTING.md`,
"Fixed after the port"):

- Structure writers: `writer-list-siblings` (a block next to a list item was dropped).
- Structure writers: `writer-cell-blocks` (the blocks in a wrapper in a table cell were glued).
- Structure writers: `writer-block-images` (an image at block level next to blocks was dropped).
- Structure writers: `writer-grid-budget-log` (a table cell past the grid budget was dropped with
  no log line).
- DOCX layout: `docx-nested-list-block` (the nested levels of a numbered list were not drawn).
- Rasterizer: `raster-smask-straight` (the colours of an image with an `/SMask` were divided by
  the mask alpha and wrapped above 255; `/Matte` is now removed as ISO 32000-1 11.6.5.3 says).
- Rasterizer: `raster-16bit` (a 16-bit image sample was its high byte divided by 65535, so a
  16-bit image was almost black).
- PDF writer: `pdfwrite-smask-straight` (a written PDF with a translucent image rendered back with
  the wrong colours, because the rasterizer did not read the straight colours under the `/SMask`
  as straight; a round-trip test now holds the writer and the reader to ISO 32000-1 11.6.5.3).
- CSS: `css-rem` (`rem` was read as `em`; it is now the font size of the root element).
- CSS: `css-declaration-split` (a declaration list was split at each `;`, also in `url(...)`, a
  string or a block).
- CSS: `css-keyword-ascii-case` (keywords matched with Unicode folding, so `in\u{17F}et` was
  `inset`; they are now ASCII case-insensitive, and `page: Auto` is the keyword `auto`).
- CSS: `css-number-grammar` (numbers followed the Go float syntax, so `1_000`, `0x1p3`, `inf`
  and `nan` were numbers, and `1e3px` was not 1000 px; they now follow CSS Syntax 3).
- CSS: `css-position-keywords` (`object-position: right 25%` gave x = 25 %; it is now x = right,
  y = 25 %, and `background-position: top 5px` is invalid, as CSS Values 4 says).
- CSS: `css-background-slash` (in the `background` shorthand all text after `/` was the size, so
  `url(a) top / cover fixed` was invalid; the layer now follows CSS Backgrounds 3).
- CSS: `css-auto-fill-count` (`repeat(auto-fill, 0.000000001px)` counted its repetitions one by
  one with no limit; the count is now computed and limited to 100 000 tracks).
- CSS: `css-shorthand-invalid` (`border: 1px bogus red` ignored `bogus`, and other shorthands set
  part of their longhands from a bad value; such a declaration is now ignored as a whole).
- CSS: `css-no-probe` (a declaration with `var()` whose value was equal to a probe value, such as
  `z-index: 24415` or `font-weight: bold`, was dropped; a property now reports whether it
  accepts a value).
- CSS: `css-var-invalid-later` (after `color: var(--invalid)` a later `color: red` did not
  apply; each declaration after an invalid `var()` now applies as usual).
- CSS: `css-font-size-relative` (`font-size: 2em` was 2 px and `150%` was 150 px; `em`,
  percentages, `larger` and `smaller` are now of the parent's font size, and a negative size is
  invalid).
- CSS: `css-integer-clamp` (`z-index: 99999999999999999999` wrapped to 7766279631452241919, and
  the other integers out of range were invalid; CSS integers are now clamped to the supported
  range, and counters and `:nth-*()` tests do not wrap).
- CSS: `css-custom-ident-case` (page names, `string-set` names and running element names were
  lower-cased, so `@page Chapter` matched `page: CHAPTER`; they are custom idents and now keep
  their case).
- CSS: `css-font-keywords` (`font-weight` and `font-style` accepted any value, so
  `font-style: bogus` set upright text and `font-weight: bolder` set normal; they now follow CSS
  Fonts 4, an invalid value is ignored, `bolder` is bold, and a weight above 500 is bold).
- CSS: `css-escapes-url-token` (the tokenizer had no escapes and no url token, so
  `content: "\201C"` showed `\201C`, `.\31 0px` matched nothing, and a comment or a quote in an
  unquoted `url(...)` broke the value; escapes in idents, strings and hashes and the url token
  now follow CSS Syntax 3).
- CSS: `css-position-3-4` (positions of three and four components, such as
  `right 10px bottom 20px`, were invalid; they now give offsets from an edge in
  `background-position`, `object-position` and the `at` of a radial gradient).
- CSS: `css-var-shorthand-unset` (an invalid `var()` unset only declarations with the same
  property name; now it unsets each longhand of a shorthand, and a longhand of an earlier
  shorthand, in its place in the cascade).
- Layout: `table-grid-budget-log` (a table cell past the grid budget of the CSS table layout was
  dropped with no log line).
- Layout: `grid-auto-tracks-cycle` (each implicit grid track had the first size of
  `grid-auto-rows` / `grid-auto-columns`; the implicit tracks now take the sizes of the list in
  turn).
- Layout: `grid-abspos-not-items` (an absolutely positioned child of a grid took a grid cell;
  it is now out of the grid items and positioned in its containing block).
- Layout: `percent-height` (a percentage `height`, `min-height` or `max-height` was of the width
  of the containing block; it is now of its height, and `auto` when that height depends on the
  content; the root and the body take the page area).
- Layout: `background-layer-values` (each background layer used the repeat, position, size,
  origin and clip of the first layer; the background longhands are now comma lists with one
  value for each layer, which repeat when shorter than the list of images).
- Layout: `inset-shadow-rounded` (a box with rounded corners painted no inset shadow; it is now
  painted in the padding box with its radii).
- Layout: `relative-offset-rules` (a relatively positioned box left its underlines, the borders
  of its inline boxes and the origin of its transform in place; they now move with the box).
- Layout: `caption-positioned` (a relatively positioned box in a table caption was not drawn; a
  caption is now a block formatting context that paints its positioned descendants).
- Layout: `anon-fragment-identity` (the content of an anonymous table cell was painted under a
  zero matrix and was not drawn; an anonymous box now has the identity transform).
- Layout: `bidi-l2` (a number or an embedding in right-to-left text was in the wrong visual
  order; the line order is now the full rule L2 of UAX #9).
- Layout: `fragment-own-background` (the background image or gradient of a box that a page break
  splits was displaced; each part now paints its slice of the background).
- Layout: `fragment-relative-split` (a relatively positioned block that a page break split was
  painted whole on the page of its top; each part is now painted on its page).
- Layout: `paginate-root-children-once` (a visible child of the root other than the body was
  painted on each page, one page margin lower on each; it is now on the first page only).
- SVG: `svg-use-of-use` (a `use` that named a `use` drew nothing; only a `use` on a real
  circular reference is now in error, also when the cycle goes through its ancestor).
- SVG: `svg-stop-style` (a `style` attribute or a stylesheet rule on a gradient `stop` had no
  effect, and `currentColor` and `inherit` on a stop did not see its ancestors; `stop-color` and
  `stop-opacity` now take the cascade).
- SVG: `svg-stop-opacity-multiply` (`stop-opacity` replaced the alpha of `stop-color`, so a
  stop colour such as `hsla(…, 0.5)` was opaque; the two now multiply).
- SVG: `svg-mask-inherit` (the content of a `mask` skipped the `mask` element when it inherited,
  so `<mask fill="white">` had no effect on its shapes; it now inherits from the `mask` element,
  and `display: none` on the mask or its ancestors does not hide the content).
- SVG: `svg-percent-lengths` (a percentage on a shape attribute, such as `width="50%"`, was 0;
  it is now of the viewport width, height or normalized diagonal, and of the bounding box in
  `objectBoundingBox` content).
- SVG: `svg-mask-url-space` (a `mask="  url(#id)"` with white space before `url(` on a `mask`
  element gave a wrong id, so a cycle of masks was not found; the white space is now skipped).
- SVG: `svg-font-weight` (`bolder` and `lighter` stepped the weight by 100, so `bolder` text
  in a normal parent was not bold, a weight from 501 to 599 was not bold, and a number in the
  `font` shorthand was not a weight; SVG text now uses the CSS Fonts 4 parser of the CSS crate).
- PDF filters: `ascii85-overflow-error` (an ASCII85 group above `s8W-!` wrapped to 32 bits; it
  is now an error).
- PDF filters: `predictor-params-error` (predictor parameters out of range wrapped as Go `int`
  or were read as the default; they are now an error).
- PDF filters: `zlib-ignore-checksum` (a zlib stream with a bad checksum or corrupt data was
  decoded again as raw deflate; the data is now inflated one time and the checksum is not read).
- PDF functions: `function-error-range` (a Type 4 program error gave zeros out of `/Range`; the
  zeros are now clamped to the range and the error is logged).
- PDF functions: `function-not` (Type 4 values had no type, so `1 not` gave 0; integers, reals
  and booleans now have the PostScript types, and `not` is logical for a boolean and bitwise for
  an integer).
- PDF functions: `postscript-number-syntax` (Type 4 numbers followed the Go float syntax, so
  `1_000`, `0x1p3`, `inf` and `nan` were numbers; they now follow ISO 32000-1 7.3.3, and an
  unknown word is a parse error).
- PDF: `pdf-empty-kids` (a page tree node with an empty `/Kids` and no `/Type` was a page; it is
  now a page tree node with no pages).
- PDF: `pdf-null-decodeparms` (each stream read the inline image key `/DP`, and a null
  `/DecodeParms` hid it; `/DP` is now read for inline images only, where a null value is absent).
- Rasterizer: `raster-decode-smask-indexed` (the `/Decode` of a soft mask, of an Indexed image
  and of a gray JPEG was ignored; it now maps the samples as ISO 32000-1 8.9.5.2 says).
- Fonts: `type1-cmap-standard-names` (the Type 1 character map took the last glyph of each
  character, so `$` was `dollar.oldstyle`, and mapped U+0000 to a glyph; the standard glyph name
  now wins, and a name with no character is not mapped).
- Fonts: `sfnt-no-os2-metrics` (an SFNT with no OS/2 table got the default ascent, descent and
  line gap; it now uses `hhea`).
- PDF content: `content-text-softmask` (text under a soft mask was painted with no mask; it is now
  masked as each other paint is).
- PDF content: `content-pattern-sink` (a pattern fill did not go to the graphics sink, so the
  structure extraction did not see the path).
- PDF and fonts: `no-go-int-wrap-pdf` (object numbers, xref `/W` widths, object stream offsets,
  LZW `EarlyChange`, font widths, ToUnicode ranges, CBDT, COLR and WOFF2 offsets no longer wrap
  as Go integers; an out-of-range value is an error or is not used).
- System fonts: `osfont-exact-family` (on macOS Go found "Arial Unicode MS" for `Arial`,
  rejected it and used a bundled face; the installed family is now found by its exact name).
- XLS: `xls-formula-string` (the string result of a formula was lost when a record other than
  SHRFMLA, ARRAY or TABLE stood before its STRING record; it now belongs to the formula up to the
  next cell).
- XLS: `xls-codepage-encoding-rs` (BIFF5 text in a CJK code page lost the private use
  characters and the GB18030-2022 GBK pairs, and Windows code pages gave U+FFFD for unmapped
  bytes, as Go `x/text` did; the code pages that `encoding_rs` has now decode as the WHATWG
  Encoding Standard says).
- XLSX editor: `xlsx-pivot-ids` (a new relationship id or pivot `cacheId` after the largest id
  wrapped to a negative number past `i64::MAX`, and a `cacheId` could pass `u32::MAX`; a new id
  is now the next free id in the range).
- XLSX editor: `xml-bom-not-text` (a leading byte order mark of a part was kept as a text node
  and written back; it is now the encoding signature only, and a part written again has no
  mark).
- PDF structure extraction: `extract-list-kind` (a bulleted item followed by a numbered item was
  one list with the tag of the first; a change of list kind now starts a new list).
- PDF structure extraction: `extract-emphasis` (bold and italic text was never found; the style
  of each font now comes from its name and descriptor, and a paragraph or list item keeps its
  bold and italic runs).
- PPTX: `pptx-xfrm-frame` (an extension list entry after the transform of a shape set its size
  to 0; the frame now comes from the `xfrm` only).
- PPTX: `pptx-field-text` (the text of a field, such as a slide number or a date, was dropped;
  it is now a run).
- PPTX: `pptx-line-break` (a run whose text was a line feed was a line break; only `a:br` is a
  break now).
- PPTX: `pptx-single-rels` (with two main parts, two layouts of a slide or two masters of a
  layout, one was taken at random; such a package is now an error).
- XLSX, XLS: `no-go-int-wrap-time` (a serial out of the date range -9999-01-01 to 9999-12-31 is
  a number, not a meaningless date; `set_date` of such a time is an error, and a date after
  about 2191 gets its correct serial).
- XLSX: `no-go-int-wrap-xlsx` (a cell past column XFD or row 1048576 is a bad reference, a row or
  column number out of the sheet is ignored, a shared formula moved out of the sheet gives
  `#REF!`, the editor rejects cells, columns, notes and frozen panes out of the sheet, and new
  sheet and format ids stay in `xsd:unsignedInt`; `set_col_width`, `clear_col_width` and
  `set_frozen` now return `Result`).
- CSS: `no-go-int-wrap-css` (`:left` and `:right` no longer compute the page number with
  wrapping addition; no output changes).
- CSS: `css-unit-ascii-case` (`1PX` and `2Em` were not lengths; units are ASCII
  case-insensitive).
- CSS: `css-id-hash` (`#123` was an id selector; only a hash whose name starts an identifier is).
- HTML: `legacy-font-size` (`<font size="++1">` was size 4, and `size="+1x"` was ignored; the
  HTML rules for parsing a legacy font size now apply).
- HTML: `ua-small-big` (`<small>` and `<big>` did not change the font size).
- CSS: `css-rule-tokens` (a `{` or `}` in a string broke the rules of a sheet, and an at-rule
  with no block, such as `@import` or `@charset`, took the next rule with it; a sheet is now
  read as tokens).
- CSS: `css-em-computed-font-size` (`line-height: 2em; font-size: 20px` used the font size before
  the `font-size` declaration; `em` in `line-height`, `font` and `transform` is now of the
  computed font size of the element).
- CSS: `css-object-position-lengths` (`object-position: 10px 2em` was invalid; it is now a
  `<position>` with lengths; `ImageItem` has `pos_x_px` and `pos_y_px`).
- CSS: `css-grid-area-lines` (`grid-area: main; grid-row: 1` ignored the `grid-row`, and
  `grid-row: main` did not use the area; `grid-area: main` now sets the four lines to `main`;
  `GridPlacement::area_name` is removed).
- CSS: `css-font-weight-number` (the weight was a bool, so `bolder` in a parent of weight 300
  was bold; `ComputedStyle::font_weight` is now the computed number, `bold()` and `set_bold`
  replace the `bold` field, and `<b>` and `<strong>` are `bolder`).
- Layout: `abs-cb-padding-box` (an absolutely positioned box used the content box of its
  positioned ancestor as its containing block, not the padding box).
- Layout: `rel-offset-percent-height` (a relative `top` or `bottom` percentage was 0 also with
  a definite containing block height; with no definite height it is now `auto`).
- Layout: `canvas-body-background` (the canvas took the background of the first block child of
  the root, not of the `body` element; `BoxNode` has `is_body`).
- Layout: `flex-grid-definite-height` (the height that flex and grid items fill ignored
  `box-sizing`, `min-height` and `max-height` of the container).
- Layout: `abs-stretched-definite-height` (an absolute box with `top`, `bottom` and an auto
  height gave its children no definite height).
- Layout: `replaced-percent-height-auto` (a percentage height of a replaced box with no
  definite basis used the `height` attribute; it is now `auto`, with no log line).
- Layout: `table-column-budget-log` (the columns of column boxes past the column limit were
  dropped with no log line).
- Layout: `vertical-extent-used-height` (the overflow check of a vertical writing-mode run read
  a percentage or `em` height as points).
- Layout: `outer-shadow-rounded` (the outer `box-shadow` of a rounded box was a rectangle; it
  now has the radii of the border box grown by the spread; `CornerRadii::spread` is new).
- CSS, layout: `background-repeat-style` (`background-repeat` had no `space`, no `round` and
  no two-value form; `ComputedStyle::background_repeat` is a list of `BackgroundRepeat`, and
  `BackgroundImageItem::repeat_x`/`repeat_y` are a `TileRepeat`).
- CSS: `css-wide-keywords` (`inherit`, `initial` and `unset` were not valid values).
- CSS: `border-line-width-currentcolor` (the initial border width was 0 and the colour
  transparent; `thin`, `medium`, `thick` and `currentcolor` were not valid; a `currentcolor`
  border now has the final `color` of the element; `ComputedStyle::border_current_color` is
  new).
- Layout: `table-col-width-no-cells` (a column of `col` boxes with a width and no cell had the
  width 0).
- HTML: `css-import-sheet-urls` (`@import` was not read; a URL in a linked sheet was resolved
  against the document, not the sheet; `Stylesheet::imports`, `Stylesheet::map_urls` and
  `omnidoc_css::Import` are new).
- Layout: `grid-abspos-area-cb` (an absolutely positioned grid child with grid lines used the
  padding box of the grid, not its grid area, as its containing block).
- CSS: `css-selector-combinators` (a selector with `>`, `+` or `~` was dropped;
  `Node::prev_sibling` and `ElementRef::prev_sibling` are new).
- Layout: `gap-percent` (a percentage `column-gap` or `row-gap` was 0).
- SVG: `svg-zero-viewbox` (a `viewBox` with a width or height of 0 was ignored; it now
  disables rendering; `ViewBox::disables_rendering` is new).
- Resources: `dir-loader-svg-type` (`DirLoader` gave a `.svg` file no content type, so an SVG
  image from a file was not drawn).
- Layout: `paged-positioned-body` (in pages, a relatively positioned body was painted whole
  again on the first page, with its absolutely positioned children).
- SVG: `svg-memo-viewport` (clip paths, masks, markers and filters used in two viewports
  render correctly in each).
- SVG: `svg-mask-cycle-cascade` (mask cycles are found also when the mask comes from CSS).
- SVG: `svg-display-referenced` (`display: none` on a clipPath, a marker or their ancestors
  does not hide the referenced content).
- SVG: `svg-stroke-percent` (percentage stroke-width, dasharray and dashoffset resolve against
  the viewport diagonal).
- SVG: `svg-viewbox-viewport` (content inside a viewBox resolves percentages against the
  viewBox).
- SVG: `svg-style-import` (an SVG `<style>` reads its `@import` rules).
- CSS: `css-single-token` (a value with extra tokens after its grammar is invalid).
- CSS: `css-keyword-case` (keywords such as `line-height: NORMAL` are case-insensitive).
- CSS: `css-border-longhands` (invalid `border-*-style` and `border-width` values are refused).
- CSS: `css-inset` (the `inset` shorthand is supported).
- HTML: `html-sheet-order` (`<style>` and `<link>` sheets cascade in document order, and
  `<link media>` applies).
- CSS: `css-clip` (the `clip` property clips absolutely positioned boxes).
- CSS: `css-positioned-tree-order` (relative and absolute boxes with the same z-order paint in
  tree order).
- CSS: `css-flex-column-max-height-wrap` (a column flex container with an auto height wraps at
  its `max-height`).
- CSS: `css-grid-percent-row-gap` (a percentage row gap in an auto-height grid resolves against
  the used height).
- CSS: `css-grid-abspos-self-align` (absolutely positioned grid children are self-aligned in
  their grid area).
- CSS: `css-grid-implicit-before` (a grid line before the explicit grid makes implicit tracks).
- CSS: `css-grid-item-margins` (grid items keep their margins, auto margins and min/max sizes,
  and tracks size to the margin box).
- CSS: `css-content-distribution-normal` (the initial content and item alignment is `normal`:
  auto grid tracks and flex lines stretch, replaced grid items align to start).
- CSS: `min-content-empty-line` (the min-content width does not split a word after a leading
  space).
- CSS: `bg-natural-size` (an SVG background with no width, height or ratio is sized by CSS
  Images 3).
- Layout: `split-bfc-floats` (a float in a block that breaks across pages is painted once, on
  its page, and is not cut).
- CSS: `css-gap-legacy-aliases` (`grid-gap`, `grid-row-gap` and `grid-column-gap` are
  supported).
- XLSX: `xlsx-date-layout-no-panic` (a date layout that is not known matches no date; it does
  not panic).
- PPTX: `pptx-indent-level-range` (a paragraph level outside 0 to 8 is clamped to that range).
- DOCX: `docx-layout-panic-log` (a layout panic is logged as a warning, as for HTML).
- XLSX editor: `xlsx-edit-row-limits` (the row and style setters refuse rows outside
  1..=1048576 and columns outside 1..=16384; `set_row_height`, `clear_row_height` and
  `clear_row_style` return `Result`; `Error::NoSheetData` is removed).
- XLSX editor: `xlsx-edit-xml-chars` (notes and pivot tables drop characters that XML does not
  allow).
- DOCX writer: `docx-note-ref-id-0` (a footnote or endnote reference of id 0 is written).
- XML: `xml-simple-case-fold` (`equal_fold` is Unicode simple case folding: ς matches σ, and İ
  no longer matches i).
- HTML/SVG: `markup-keyword-ascii-case` (`rel=stylesheet`, `type=text/css` and `@import` match
  ASCII case only).
- XML: `xml-unmarshal-strict` (a repeated element that the schema allows once, text or a second
  element after the root, and a DOCTYPE are errors; `kids2` returns `Result`; new `Repeated`,
  `ShapeError`, `one()` and `XmlError` variants `TextOutsideRoot`, `AfterRoot`, `Repeated`).
- ZIP, DOCX, CLI: `checked-arithmetic` (offsets and sizes that overflow are format errors;
  `omnidoc_zip::dos_time` clamps each field; relationship ids, list counters and merge columns
  do not wrap; a negative `w:hanging` is not read).
- Text layout: `inline-table-generator` (the Unicode tables are generated from Unicode 18 data).
- PDF fonts: `font-encoding-generator` (each Latin glyph name of Annex D.2 in `/Differences`
  gives its character; before, accented names and quotes gave 0).
- XLS: `xls-charmap-generator` (the DOS code page tables have a generator and a data file).
- PDF: `tiff-predictor-depths` (TIFF predictor 2 now decodes 1, 2, 4 and 16-bit components).
- PDF: `postscript-plrm-errors`, `postscript-round-half-up` (in PostScript functions, division
  by zero, `sqrt`/`ln`/`log` out of range and non-finite results are program errors, not 0;
  `round` rounds a half up).
- PDF: `filter-abbreviations-inline-only` (filter abbreviations are accepted only in inline
  images, and a full key wins over its abbreviation).
- PDF: `pdf-page-out-of-range` (a page index past the end gives `ErrorKind::PageOutOfRange`).
- Images: `webp-key-frame` (a lossy WebP frame that is not a key frame is an error, not 0 × 0).
- HEIF: `hevc-pps-per-slice` (each slice uses the PPS that it names; slices that name different
  PPSs are an error).
- Fonts: `osfont-ttc-face` (the OS font provider gives the face of a collection that it found,
  for example bold Helvetica from `Helvetica.ttc`).
- PDF writer: `pdfwrite-font-descriptor` (fonts have their PostScript names and real Flags and
  ItalicAngle, so bold and italic survive a round trip).
- Extraction: `extract-synthetic-emphasis`, `extract-emphasis-blocks` (synthetic bold and slant
  are found, and headings and table cells keep bold and italic).
- XLSX: `xlsx-rgb-hex` (security: a fill colour was checked only by its length, and the HTML of
  a workbook wrote it into the `style` attribute with no escape, so a crafted workbook could put
  markup into the HTML output; now a colour must be hex, and the attribute is escaped).
- CLI: `cli-margin-zero` (`convert --margin 0` gave the default margin, not no margin; a
  negative margin is now an error).
- CSS: `css-absolute-units` (the `in`, `cm`, `mm`, `Q` and `pc` units were not read in
  property values, and `pt` was the same as `px`; now 1in = 96px = 72pt, as CSS Values 4 §6.2
  says).

## [1.1.2] — 2026-10-29

No breaking API changes. The behaviour changes listed under "Fixed" fix bugs.

### Added

- **`pkg/xlsx` hidden rows and columns**, read on both the `Workbook` and the editor:
  `Sheet.HiddenRows`/`HiddenCols`, with `SheetEdit.RowHidden`/`SetRowHidden` and
  `ColHidden`/`SetColHidden`. A hidden row keeps its height, and `SetColHidden` splits a
  covering `<col>` range so the column keeps its width and style. A write that changes nothing
  leaves the part byte-identical.

### Fixed

- `SetColWidth` replaced the column's `<col>` with a new one, so the column lost its style and
  any hidden flag. It now splits the covering range and changes only the width. `ClearColWidth`
  likewise removes only the width.
- Splitting a `<col>` range put the right-hand part at the end of `<cols>`, and a new `<col>` was
  always added at the end. Both now go in min-ascending order, as Excel writes them.

### Documentation

- `docs/REQUEST-tinycld-calc-xlsx.md` marks item 10 (hidden rows and columns) as released in
  v1.1.2.

## [1.1.1] — 2026-10-29

### Documentation

- `docs/REQUEST-tinycld-calc-xlsx.md` marks items 1–9 as released in v1.1.0 and adds item 10:
  read and write the `hidden="1"` flag on rows and columns.

## [1.1.0] — 2026-10-29

No breaking API changes: `gorelease -base=v1.0.0` reports only additions. The behaviour
changes listed under "Changed" fix bugs or match what Excel does.

### Added

- **PDF images in every structure output.** PDF → HTML, Markdown, DOCX, PPTX, EPUB, and RTF
  now keep each painted image, in reading order, with its orientation (`/Rotate`, CTM) and
  clip box. Plain text and CSV/TSV/XLSX omit images by design. Images under 2 pt are skipped.
- `HTMLWriteOptions` and `MarkdownOptions` take `ImageDir`/`ImageRef`, and the CLI takes
  `--images-dir DIR` for md/html output, to save embedded images as files and link them
  instead of inlining `data:` URIs.
- **`pkg/xlsx` sheet facts**, read on both the `Workbook` and the editor:
  - `Sheet.HideGridLines`, with `SheetEdit.ShowGridLines`/`SetShowGridLines`.
  - `Sheet.AutoFilter`, with `SheetEdit.AutoFilter`/`SetAutoFilter`. Every filter kind is
    typed, with a verbatim `Raw` passthrough. The hidden `_xlnm._FilterDatabase` name follows
    the filter.
  - `Sheet.Hyperlinks`, with `SheetEdit.Hyperlinks`/`SetHyperlinks` (external URLs through
    the sheet relationships).
  - `SheetEdit.DefaultRowHeight`/`DefaultColWidth`, with `SetDefaultRowHeight` and
    `SetDefaultColWidth`.
- **`pkg/xlsx` workbook facts:** `Workbook.DefaultFont` and `File.DefaultFont()` (the Normal
  style's font). `Serial1900`/`SerialFrom1900` convert serials for a `Date1904` workbook.
- **`pkg/xlsx` pivot layout**, read and written by `AddPivotTable`, so it survives a
  remove-then-add save:
  - the `x="-2"` Values placeholder (`ValuesAxis`/`ValuesPosition`);
  - `PivotValueField.NumFmt`;
  - `AxisSort` and `LocationInfo`;
  - the data, header, grand-total, missing, and error captions;
  - `CacheFields`, which keeps the producer's cache field names.
- `testdata/xlsx/google-export.xlsx`: an anonymized Google Sheets export, with the facts
  above pinned against it.

### Changed

- `Sheet.DefaultColWidth` is never 0. A sheet that declares no `defaultColWidth` gets the
  width Excel derives from `baseColWidth` and the default font (9.140625 for Calibri 11 or
  Arial 10).
- `Style.Font` fills a missing size or name from the workbook default font.
- Grid cells with no `<c>` element carry a style (the row's, else the column's, else xf 0),
  so `Cell.Style` is never nil, as documented.
- `PivotTables()` no longer lists the Values placeholder as an empty-named axis field.
- `AddPivotTable` names cache fields by the header's display text (a numeric header was
  `FieldN`), numbers repeated headers (`" "`, `" 2"`), and writes the Values placeholder when a
  table has two or more value fields.
- A style edit, or a custom pivot number format, on a workbook with no styles part creates
  the part instead of failing. `NumFmt: "General"` maps to id 0 instead of a custom record.

### Fixed

- An embedded TrueType/OpenType font with no `cmap` table (allowed for CIDFontType2) loads.
- `pkg/xlsx` editor:
  - `r:id` attributes on a sheet the editor created had no `xmlns:r` declaration (seen with
    `SetComment`).
  - `MoveSheet`/`DeleteSheet` left `localSheetId`, `activeTab`, and `firstSheet` on the wrong
    sheet.
  - `SetName` left the sheet's own `_FilterDatabase` and print names on the old name.
  - Hyperlink targets without `TargetMode` read differently in the two views.
  - ISO-strict hyperlinks did not resolve.

### Security

- `golang.org/x/net` v0.62.0 fixes GO-2026-6866 and GO-2026-6860, which reach `html.Parse` and
  `html.Render`.
- CI and release builds use the latest Go 1.26 patch, for the standard-library advisories.

## [1.0.0] — 2026-09-01

### Changed — BREAKING

- **The module was renamed** from `github.com/nathanstitt/doctaculous` to
  `github.com/nathanstitt/omnidoc`. Existing users must update their import paths;
  there is no compatibility shim.
- **The public API shrank from 16 packages to 7.** `omnidoc`, `docx`, `xlsx`, `pdf`,
  `crop`, `heif`, and `resource` remain public; the engine internals (`css`, `html`,
  `layout`, `font`, `render`, `markdown`, `rtf`, `pptx`, `epub`, and the rest) moved
  under `pkg/internal/`. Nothing an application should have been importing was
  removed, but anything reaching into the engine directly will no longer compile.
  This is the surface a v1.0.0 tag would freeze, which is why it was narrowed first.
- `Convert`, `ConvertFile`, and the `Open*` family take a `context.Context` on the
  paths that do layout work, so a pathological document can be cancelled rather than
  wedging the calling goroutine.
- `RasterOptions.FontProvider`, `SVGOptions.FontProvider`, and `WithSystemFontProvider`
  are now typed with the exported `FontProvider` and `SystemFontProvider` interfaces.
  They previously named interfaces from an internal package, which compiled but no
  importer could refer to. The method sets are identical, so an existing
  implementation keeps working unchanged.
- `docx.ParseNumberingForTest`, a test hook that had leaked into the public surface,
  is removed.
- **`pkg/docx` and `pkg/xlsx` take a `context.Context`** on every entry point that
  parses or serializes a package: `docx.Open`/`OpenBytes`/`OpenReaderAt`/`Write`/`Bytes`
  and `xlsx.Open`/`OpenBytes`/`Edit`/`File.Save`/`File.SaveTo`. The context is checked
  per body block and per part in docx, and per row and per part in xlsx, so a hostile
  file can be abandoned mid-parse. Pass `context.Background()` to keep the old
  behaviour; a nil context is tolerated and means the same.
- **The per-format openers are now one consistent family**: every input has
  `Open<Format>File(path, opts...)` and `Open<Format>Bytes(data, opts...)`. The twelve
  option-less `Open<Format>(path)` shorthands (`OpenHTML`, `OpenDOCX`, `OpenCSV`, ...)
  are removed — each was `Open<Format>File` with no way to pass options — and DOCX
  gained `OpenDOCXFile` plus options on `OpenDOCXBytes`. The generic `Open`/`OpenAs`/
  `OpenBytes`/`OpenBytesAs`/`OpenReader`/`OpenReaderAs` family is unchanged.
- **`xlsx.Cell` and `xlsx.Sheet` drop their redundant flat fields.** `Cell.Bold`,
  `Cell.Italic`, `Cell.FillRGB`, and `Cell.Align` duplicated what `Cell.Style` already
  carries (`Style.Font.Bold`, `Style.Fill`, `Style.Alignment.Horizontal`); `Cell.Style`
  is now never nil so the replacement reads are unconditional. `Sheet.Hidden` duplicated
  `Sheet.Visibility`; compare against `SheetVisible`.
- **The CLI is `convert` and `rasterize`.** The pre-conversion-matrix subcommands
  `topdf`, `todocx`, `tomd`, and `tohtml`, and the bare `--in/--out` form that guessed a
  subcommand from extensions, are removed; every one of their flags exists on `convert`.
- `OpenHTMLBytesContext`, `OpenHTMLFileContext`, and `OpenURLContext` are removed;
  pass `WithContext(ctx)` to the plain openers instead. It bounds exactly what they
  did, the HTTP fetch in `OpenURL` included.

### Added

- **`margin: 0 auto` centres.** Horizontal `auto` margins resolve per CSS 2.1 §10.3.3
  — the most common centering idiom in CSS previously did nothing, silently.
- Vertical writing modes: `writing-mode` and `text-orientation` on the HTML and SVG
  paths, with vertical font metrics.
- SVG output, and WebP encoding.
- Error sentinels (`ErrSheetNotFound`, `ErrNoStructure`, `ErrPageOutOfRange`,
  `ErrTooDeeplyNested`, `ErrAnimatedImage`, `ErrRegionUnsupported`) so callers can
  branch on failure kinds with `errors.Is` instead of matching strings.
- `Document.RasterizePageRegion` renders a window of a page at the same pixels as the
  corresponding crop of the full render, for viewers and tiled thumbnails; every
  input except PDF supports it.
- `DirFontProvider`, a ready-made `FontProvider`/`SystemFontProvider` over a directory
  of font files — the type the file-based openers already installed for fonts beside a
  document, now constructible by callers.
- Runnable examples for `Convert`, `ConvertFile`, `Open`, and `RasterizePage`.
- A `-v` flag on the CLI, surfacing the degradation logs the library already emitted.

### Fixed — hardening

A dedicated pass fuzzed every parser and fixed each crash and hang it found. Before
it, several formats could be crashed or hung by a file of a few kilobytes.

- Panics and stack overflows on malformed PDF, XLSX, SVG, HTML, Markdown, RTF, CSS,
  and font input.
- Unbounded allocation and decompression bombs: a 512 MB cap per decoded stream, plus
  an aggregate part budget for DOCX and EPUB archives.
- Integer overflows in image dimensions, spreadsheet cell references, table spans, and
  grid track counts, now checked by division rather than multiplication.
- Cycles in the PDF page tree and object streams.

Three of the defects were in dependencies rather than in this code.

### Fixed — API

- `OpenURL` honours `WithContext` for the HTTP fetch itself, not only for the layout
  after it; previously only the removed `OpenURLContext` bounded the fetch.

### Performance

- Box-shadow blur runs through a single coverage plane instead of four RGBA channels.
- Axial and radial shading ramps are memoized per shading rather than re-evaluated
  per pixel.

### Fixed — rendering

- Silent degradations that changed output with nothing in the log now warn once:
  `@font-face` `unicode-range` and `font-display`, `position: relative` on a
  non-replaced inline box, and empty-block margin collapse-through.
- Flex content height with margins; overflow clipping with `max-height`.

### Security

- CI now runs `govulncheck` on every push and PR. It is reachability-aware, so it
  reports an advisory only when a path in this module actually calls the vulnerable
  symbol.
- Its first run found **9 reachable vulnerabilities in dependencies**, now fixed by
  upgrading `golang.org/x/net` v0.43.0 → v0.55.0 (8, all in the HTML parser this
  project's core path calls) and `golang.org/x/image` v0.43.0 → v0.45.0 (1).
- One of those, GO-2026-4440, is the quadratic HTML-nesting blowup this project had
  already found by fuzzing and worked around with its own depth limit. Upstream has now
  fixed it with a limit of the same shape, so the local guard was re-matched to
  upstream's (4096 → 510) rather than left as unreachable dead code.
- Release binaries are built on the latest 1.25 patch as well; the release workflow
  had the same exact-pin problem as CI.
- CI was building and testing on **go1.25.0** — `setup-go` treats `go.mod`'s `go`
  directive as an exact pin rather than a minimum — leaving it fourteen patch releases
  behind with 8 known standard-library vulnerabilities. CI now tracks the latest 1.25
  patch; `go.mod` still states the real minimum.

### Fixed — portability

- CI now runs the suite on Linux, macOS, and Windows; previously only Linux. The first
  Windows run found that the repo had no `.gitattributes`, so text goldens were checked
  out as CRLF while the engine emits LF, failing every byte-compared `.svg`/`.md`/
  `.txt`/`.html` golden. Line endings are now normalized, and every binary fixture
  format is marked explicitly.

### Documentation

- The v1 planning document and the per-feature design specs under `docs/` were
  removed once their contents had shipped; they remain in git history, and
  `docs/BACKLOG.md` is the only list of outstanding work.
- Three overlapping backlog documents were consolidated into `docs/BACKLOG.md`,
  holding only outstanding work. Every entry was re-verified against the code, which
  found eight stale claims.
- Added `CONTRIBUTING.md`, `SECURITY.md`, and this file.

## [0.1.1] — 2026-07-29

## [0.1.0] — 2026-07-28

## [0.0.6] — 2026-07-27

Releases up to 0.1.1 predate this changelog; see the git history and the release
notes on GitHub for what they contained.

[1.1.2]: https://github.com/nathanstitt/omnidoc/compare/v1.1.1...v1.1.2
[1.1.1]: https://github.com/nathanstitt/omnidoc/compare/v1.1.0...v1.1.1
[1.1.0]: https://github.com/nathanstitt/omnidoc/compare/v1.0.0...v1.1.0
[1.0.0]: https://github.com/nathanstitt/omnidoc/compare/v0.1.1...v1.0.0
[0.1.1]: https://github.com/nathanstitt/omnidoc/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/nathanstitt/omnidoc/compare/v0.0.6...v0.1.0
[0.0.6]: https://github.com/nathanstitt/omnidoc/releases/tag/v0.0.6
