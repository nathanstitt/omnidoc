//! An open document: its pages, their sizes, and their rasters.

use std::num::{NonZeroU32, NonZeroUsize};
use std::path::Path;
use std::sync::Arc;

use omnidoc_css::Media;
use omnidoc_layout::Pages;
use omnidoc_layout_css::{build, propagate_canvas_background, BoxNode, Engine, PagedConfig};
use omnidoc_layout_font::{
    ChainFontProvider, DiskFontProvider, FaceCache, OsFontProvider, SystemFontProvider,
    DEFAULT_PROVIDER_BUDGET,
};
use omnidoc_layout_paint::paint_page;
use omnidoc_raster::RasterDevice;
use omnidoc_render::{Matrix, Pixmap, Rgba8};
use omnidoc_resource::{DirLoader, ResourceLoader};

use crate::detect::detect_format;
use crate::error::{Error, ErrorKind, Op, Repr};
use crate::format::Format;
use crate::frontends;

/// The width of the layout viewport of a document with no size, in CSS
/// pixels.
const DEFAULT_VIEWPORT_PT: f64 = 1280.0;
/// The US Letter page in CSS pixels.
pub const LETTER_WIDTH_PT: f64 = 816.0;
pub const LETTER_HEIGHT_PT: f64 = 1056.0;
/// The largest raster, in pixels.
const MAX_RASTER_PIXELS: f64 = (1u64 << 27) as f64;
/// The default of [`OpenOptions::image_pixel_limit`]: the pixel cap of the
/// image decoders.
const MAX_IMAGE_PIXELS: u64 = 1 << 27;

/// The options of an open.
#[derive(Clone)]
pub struct OpenOptions {
    viewport_pt: f64,
    page_height_pt: f64,
    paged: bool,
    explicit_size: bool,
    loader: Option<Arc<dyn ResourceLoader>>,
    sys: Option<Arc<dyn SystemFontProvider>>,
    bundled_fonts: bool,
    fallback_font_dir: Option<String>,
    /// The directory of a document that was opened from a file: its fonts
    /// are found before the fonts of the operating system.
    doc_font_dir: Option<String>,
    media: Media,
    /// The sheets of an XLSX input (see [`OpenOptions::sheets`]).
    sheets: Vec<String>,
    /// See [`OpenOptions::sheet_cell_budget`].
    sheet_cell_budget: usize,
    /// See [`OpenOptions::image_pixel_limit`].
    image_pixel_limit: u64,
    /// See [`OpenOptions::jbig2_dictionary_bytes`].
    jbig2_dictionary_bytes: usize,
    /// See [`OpenOptions::installed_font_budget`].
    installed_font_budget: usize,
    /// The size options in the order of the calls: a frontend that puts a
    /// page size before the caller's size options replays them after it.
    size_calls: Vec<SizeCall>,
}

#[derive(Clone, Copy)]
enum SizeCall {
    Viewport(f64),
    Page(f64, f64),
    DefaultPaged,
}

impl Default for OpenOptions {
    fn default() -> Self {
        OpenOptions {
            viewport_pt: DEFAULT_VIEWPORT_PT,
            page_height_pt: 0.0,
            paged: false,
            explicit_size: false,
            loader: None,
            sys: None,
            bundled_fonts: false,
            fallback_font_dir: None,
            doc_font_dir: None,
            media: Media::Screen,
            sheets: Vec::new(),
            sheet_cell_budget: omnidoc_xlsx::MAX_GRID_CELLS,
            image_pixel_limit: MAX_IMAGE_PIXELS,
            jbig2_dictionary_bytes: omnidoc_raster::JBIG2_DICTIONARY_BYTES,
            installed_font_budget: DEFAULT_PROVIDER_BUDGET,
            size_calls: Vec::new(),
        }
    }
}

impl OpenOptions {
    pub fn new() -> OpenOptions {
        OpenOptions::default()
    }

    /// The layout width of a document with no page
    /// size. A value of 0 or less is ignored. An image input ignores it.
    pub fn viewport_width(mut self, px: f64) -> Self {
        self.size_calls.push(SizeCall::Viewport(px));
        if px > 0.0 {
            self.viewport_pt = px;
        }
        self
    }

    /// Pages of this size, which wins over `@page`. A size that is not
    /// above 0 is ignored. An image input ignores it: an image is one page
    /// of its own pixel size.
    pub fn page_size(mut self, width_pt: f64, height_pt: f64) -> Self {
        self.size_calls.push(SizeCall::Page(width_pt, height_pt));
        if width_pt > 0.0 && height_pt > 0.0 {
            self.viewport_pt = width_pt;
            self.page_height_pt = height_pt;
            self.paged = true;
            self.explicit_size = true;
        }
        self
    }

    /// US Letter pages unless `@page` gives a size. An image input ignores
    /// it.
    pub fn default_paged(mut self) -> Self {
        self.size_calls.push(SizeCall::DefaultPaged);
        self.paged = true;
        self.explicit_size = false;
        if self.page_height_pt <= 0.0 {
            self.page_height_pt = LETTER_HEIGHT_PT;
        }
        self.viewport_pt = LETTER_WIDTH_PT;
        self
    }

    /// The options with this page size, and none of the caller's size
    /// options: an image is one page of its own pixel size, and a page size
    /// of the caller (the CLI default is US Letter, for HTML) would set the
    /// image on a larger page.
    fn with_page_size_only(&self, width_pt: f64, height_pt: f64) -> Self {
        OpenOptions {
            size_calls: Vec::new(),
            ..self.clone()
        }
        .with_page_size_first(width_pt, height_pt)
    }

    /// The options with a page size set before the caller's size options.
    fn with_page_size_first(&self, width_pt: f64, height_pt: f64) -> Self {
        let calls = self.size_calls.clone();
        let mut o = OpenOptions {
            viewport_pt: DEFAULT_VIEWPORT_PT,
            page_height_pt: 0.0,
            paged: false,
            explicit_size: false,
            size_calls: Vec::new(),
            ..self.clone()
        }
        .page_size(width_pt, height_pt);
        for call in calls {
            o = match call {
                SizeCall::Viewport(px) => o.viewport_width(px),
                SizeCall::Page(w, h) => o.page_size(w, h),
                SizeCall::DefaultPaged => o.default_paged(),
            };
        }
        o
    }

    /// The loader of linked resources (stylesheets, images, fonts).
    pub fn resource_loader(mut self, loader: Arc<dyn ResourceLoader>) -> Self {
        self.loader = Some(loader);
        self
    }

    /// The provider of system fonts, in place of the fonts of the document
    /// directory and of the operating system.
    pub fn system_font_provider(mut self, provider: Arc<dyn SystemFontProvider>) -> Self {
        self.sys = Some(provider);
        self
    }

    /// Bundled fonts only: no fonts of the operating system.
    pub fn bundled_fonts(mut self) -> Self {
        self.bundled_fonts = true;
        self
    }

    /// A directory of font files that are tried for a character that no
    /// face of the family list and no bundled face has.
    pub fn fallback_font_dir(mut self, dir: impl Into<String>) -> Self {
        self.fallback_font_dir = Some(dir.into());
        self
    }

    /// Renders only these sheets of an XLSX input, in this
    /// order (a hidden sheet too). A name that no sheet has fails the open
    /// with [`ErrorKind::SheetNotFound`]. An empty list changes nothing.
    pub fn sheets<S: Into<String>>(mut self, names: impl IntoIterator<Item = S>) -> Self {
        let names: Vec<String> = names.into_iter().map(Into::into).collect();
        if !names.is_empty() {
            self.sheets = names;
        }
        self
    }

    /// The most cells that the sheets of an XLSX, XLS, CSV or TSV input may lay out,
    /// summed over the rendered sheets. The frontend writes each place of
    /// the used range of a sheet as a `td`, and its CSS gives each `td` a
    /// border (`th, td { border: 1px solid … }`), so the count is the count
    /// of the laid-out cells (less the places that a merge covers), not
    /// the count of cells with content. The readers have no cap on a used
    /// range, as their cells are sparse: this budget is the guard. Over the
    /// budget, the open fails with the `GridTooLarge` error of the reader
    /// (`omnidoc_xlsx::Error` or `omnidoc_xls::Error`), with the range of
    /// the sheet that passed the budget and the budget as `limit`. The
    /// areas of the merges of the sheets (each clipped to its used range)
    /// are a second sum against the same budget: a valid sheet has merges
    /// that cover its range once at most, so only overlapping merges pass
    /// it. A CSV or TSV input is one sheet: its rows are padded to the
    /// widest, so it lays out rows x widest-row cells; over the budget its
    /// open fails with the error "read CSV" (or "read TSV"), whose source is
    /// `omnidoc_xlsx::Error::GridTooLarge`. The default is
    /// `omnidoc_xlsx::MAX_GRID_CELLS`.
    pub fn sheet_cell_budget(mut self, cells: usize) -> Self {
        self.sheet_cell_budget = cells;
        self
    }

    /// The most pixels of an image of the structure of a PDF input (the
    /// images that the Markdown, HTML, DOCX and other flow writers write).
    /// The limit is checked against the `/Width` x `/Height` that the image
    /// declares, before any decode: an image over it is dropped from the
    /// structure, with a warning, as an image that does not decode. The
    /// pages of a PDF that are rastered (PNG, JPEG, WebP, SVG output) do not
    /// use it. The default is 2^27, the pixel cap of the image decoders.
    pub fn image_pixel_limit(mut self, pixels: u64) -> Self {
        self.image_pixel_limit = pixels;
        self
    }

    /// The bytes that a JBIG2 image of a PDF input may hold for its symbol
    /// dictionaries and halftone patterns, past four page bitmaps (the
    /// memory limit of the JBIG2 decoder, for the page and again for its
    /// `/JBIG2Globals`). Over it the image fails to decode with a warning.
    /// It applies to the structure (flow writers) and to the pages that are
    /// rastered. The default is `omnidoc_raster::JBIG2_DICTIONARY_BYTES`
    /// (32 MiB).
    pub fn jbig2_dictionary_bytes(mut self, bytes: usize) -> Self {
        self.jbig2_dictionary_bytes = bytes;
        self
    }

    /// The most bytes of installed font files (the faces of the system
    /// font provider) that an HTML document may load, summed over the
    /// files. Each file counts once, for all its styles and lookups. A
    /// file that does not fit is skipped with a log line, and the text
    /// takes the next family or fallback, as if the family were not
    /// installed. The default is
    /// [`omnidoc_layout_font::DEFAULT_PROVIDER_BUDGET`] (512 MiB).
    pub fn installed_font_budget(mut self, bytes: usize) -> Self {
        self.installed_font_budget = bytes;
        self
    }

    /// Lays out for print media (`@media print`) in place of screen.
    pub fn print_media(mut self) -> Self {
        self.media = Media::Print;
        self
    }
}

/// The options of a raster.
#[derive(Clone, Default)]
pub struct RasterOptions {
    /// The resolution; 150 if `None` (or a value that is not above 0).
    /// With a largest raster, the resolution is a ceiling, and `None` lets
    /// the page fill the largest raster. The exception is a document that
    /// is one raster image (a PNG, JPEG, WebP or HEIC input): its page is
    /// one point for each image pixel, so `None` is 72 dpi and the raster
    /// has the pixel size of the image. A `dpi` that is set (above 0) wins.
    pub dpi: Option<f64>,
    /// The page background; opaque white if `None`.
    pub background: Option<Rgba8>,
    /// The threads of `rasterize_pages`; the number of processors if
    /// `None`.
    pub workers: Option<NonZeroUsize>,
    /// The fonts for a PDF font that is not embedded; the fonts of the
    /// operating system if `None` (unless `bundled_fonts`).
    pub font_provider: Option<Arc<dyn omnidoc_font::Provider>>,
    pub bundled_fonts: bool,
    /// The largest raster: the scale is lowered so that the page fits.
    /// `None` for no limit.
    pub max_width_px: Option<NonZeroU32>,
    pub max_height_px: Option<NonZeroU32>,
}

impl RasterOptions {
    fn dpi(&self) -> f64 {
        // A NaN resolution stays NaN, and fails the size check.
        match self.dpi {
            Some(d) if d > 0.0 || d.is_nan() => d,
            _ => 150.0,
        }
    }

    /// Whether the caller set no resolution: `None`, or a value that is not
    /// above 0 (NaN too). An image document then takes its own size.
    pub(crate) fn dpi_unset(&self) -> bool {
        !matches!(self.dpi, Some(d) if d > 0.0)
    }

    fn font_provider(&self) -> Option<Arc<dyn omnidoc_font::Provider>> {
        if let Some(p) = &self.font_provider {
            return Some(p.clone());
        }
        if self.bundled_fonts {
            return None;
        }
        Some(Arc::new(OsFontProvider::new()))
    }
}

/// The result of one page of `rasterize_pages`.
pub struct PageResult {
    pub index: usize,
    pub image: Result<Pixmap, Error>,
}

enum Renderer {
    /// `root` is the structure of the PDF, found the first time a writer
    /// asks for it.
    Pdf {
        doc: Arc<omnidoc_pdf::Document>,
        root: std::sync::OnceLock<BoxNode>,
        /// See [`OpenOptions::image_pixel_limit`] and
        /// [`OpenOptions::jbig2_dictionary_bytes`].
        images: crate::extract::ImageLimits,
    },
    /// `root` is the box tree that the writers read; an SVG document has
    /// none.
    Reflow {
        pages: Pages,
        root: Option<Box<BoxNode>>,
        /// The loader of the source, for the writers that embed images.
        loader: Option<Arc<dyn ResourceLoader>>,
    },
}

/// An open document.
pub struct Document {
    renderer: Renderer,
    format: Format,
}

impl OpenOptions {
    /// The options of a conversion first,
    /// then the caller's (which win): bundled fonts, and print media for a
    /// PDF output that asks for it.
    pub(crate) fn with_convert_defaults(mut self, bundled_fonts: bool, print: bool) -> OpenOptions {
        self.bundled_fonts |= bundled_fonts;
        if print {
            self.media = Media::Print;
        }
        self
    }

    #[cfg(test)]
    pub(crate) fn is_print_media(&self) -> bool {
        self.media == Media::Print
    }
}

impl Document {
    fn with_format(mut self, format: Format) -> Document {
        self.format = format;
        self
    }
}

impl Document {
    /// Whether the document is one raster image (see `image_html`).
    pub(crate) fn is_raster_image(&self) -> bool {
        matches!(
            self.format,
            Format::Png | Format::Jpeg | Format::Heic | Format::WebP
        )
    }

    /// The decoded pixels of an image document: the one image of its page.
    /// `None` for any other document, or when the pixels do not decode.
    pub(crate) fn source_pixels(&self, index: usize) -> Option<Arc<Pixmap>> {
        if !self.is_raster_image() {
            return None;
        }
        let Renderer::Reflow { pages, .. } = &self.renderer else {
            return None;
        };
        match pages.pages.get(index)?.items.as_slice() {
            [omnidoc_layout::Item::Image(item)] => item.img.pixels().cloned(),
            _ => None,
        }
    }

    /// The loader of the source, if it has one.
    pub(crate) fn source_loader(&self) -> Option<&dyn ResourceLoader> {
        match &self.renderer {
            Renderer::Reflow { loader, .. } => loader.as_deref(),
            // The extraction puts the images of a PDF in `data:` URIs.
            Renderer::Pdf { .. } => Some(&DataUriLoader),
        }
    }

    /// The box tree of the document for a writer of `to`.
    pub(crate) fn structure_root(&self, to: Format) -> Result<&BoxNode, Error> {
        match &self.renderer {
            Renderer::Reflow {
                root: Some(root), ..
            } => Ok(root),
            Renderer::Reflow { root: None, .. } => Err(Repr::NoStructure(to).into()),
            Renderer::Pdf { doc, root, images } => {
                Ok(root.get_or_init(|| crate::extract::lower(doc, *images)))
            }
        }
    }

    /// Decodes and encodes now the images of the structure of a PDF input,
    /// which the writers that keep images do when they first ask for them,
    /// and gives the count of images that decoded. A writer that drops
    /// images (plain text, CSV) does not decode them. Other inputs: 0.
    pub fn decode_images(&self) -> usize {
        let Renderer::Pdf { .. } = &self.renderer else {
            return 0;
        };
        match self.structure_root(Format::Html) {
            Ok(root) => count_made_srcs(root),
            Err(_) => 0,
        }
    }
}

/// Makes each lazy `src` under `b`, and gives how many were made.
fn count_made_srcs(b: &BoxNode) -> usize {
    let own = b
        .replaced
        .as_ref()
        .and_then(|r| r.lazy_src.as_ref())
        .is_some_and(|src| src.get().is_some());
    usize::from(own) + b.children.iter().map(count_made_srcs).sum::<usize>()
}

/// A loader of `data:` URIs only.
struct DataUriLoader;

impl ResourceLoader for DataUriLoader {
    fn load(
        &self,
        reference: &str,
    ) -> Result<omnidoc_resource::Resource, omnidoc_resource::LoadError> {
        omnidoc_resource::load_data_url(reference)
    }
}

/// The span of an open: `path` is the file or URL (empty for bytes), and
/// `format` is recorded when it is known (after detection if not given).
fn open_span(path: &str, format: Option<Format>) -> tracing::Span {
    let span = tracing::info_span!("omnidoc.open", path, format = tracing::field::Empty);
    if let Some(format) = format {
        span.record("format", tracing::field::display(format));
    }
    span
}

fn page_out_of_range(index: usize, count: usize) -> Error {
    Repr::PageOutOfRange { index, count }.into()
}

pub(crate) fn is_http_url(path: &str) -> bool {
    path.starts_with("http://") || path.starts_with("https://")
}

pub(crate) fn read_file(path: &str) -> Result<Vec<u8>, Error> {
    std::fs::read(path).map_err(|source| {
        Repr::Open {
            path: path.to_string(),
            source,
        }
        .into()
    })
}

/// The directory of `path`, or "." when the path has none.
pub(crate) fn dir_of(path: &str) -> String {
    match Path::new(path).parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_string_lossy().into_owned(),
        _ => ".".into(),
    }
}

impl Document {
    /// Opens a file (or an HTTP(S) URL), with the format from its content and its name.
    pub fn open(path: &str, opts: OpenOptions) -> Result<Document, Error> {
        if is_http_url(path) {
            return Document::open_url(path, opts);
        }
        let span = open_span(path, None).entered();
        let data = read_file(path)?;
        let format = detect_format(&data, path);
        span.record("format", tracing::field::display(format));
        open_detected(format, data, &dir_of(path), opts)
    }

    /// Opens a web page, fetched over HTTP(S). Its stylesheets,
    /// images and fonts are fetched relative to its URL, unless the options
    /// give a loader.
    pub fn open_url(raw_url: &str, opts: OpenOptions) -> Result<Document, Error> {
        let _span = open_span(raw_url, Some(Format::Html)).entered();
        if raw_url.is_empty() {
            return Err(Repr::EmptyUrl.into());
        }
        let u = omnidoc_resource::url::parse(raw_url).map_err(Repr::Url)?;
        if u.scheme != "http" && u.scheme != "https" {
            return Err(Repr::Scheme {
                url: raw_url.to_string(),
                scheme: u.scheme,
            }
            .into());
        }
        let loader = Arc::new(omnidoc_resource::HttpLoader::new(u));
        let data = loader.load("").map_err(Repr::Fetch)?;
        let mut opts = opts;
        if opts.loader.is_none() {
            opts.loader = Some(loader);
        }
        html_document(&data.data, opts)
    }

    /// Opens a file in a given format. A URL is opened only as HTML.
    pub fn open_as(format: Format, path: &str, opts: OpenOptions) -> Result<Document, Error> {
        if is_http_url(path) {
            if format == Format::Html {
                return Document::open(path, opts);
            }
            return Err(Error::from(Repr::UrlNotHtml {
                url: path.to_string(),
                format,
            })
            .with_kind(ErrorKind::Other));
        }
        let _span = open_span(path, Some(format)).entered();
        let data = read_file(path)?;
        open_detected(format, data, &dir_of(path), opts)
    }

    /// Opens a document from bytes, with the format from the content.
    pub fn open_bytes(data: Vec<u8>, opts: OpenOptions) -> Result<Document, Error> {
        let span = open_span("", None).entered();
        let format = detect_format(&data, "");
        span.record("format", tracing::field::display(format));
        open_detected(format, data, "", opts)
    }

    /// Opens a document from bytes in a given format.
    pub fn open_bytes_as(
        format: Format,
        data: Vec<u8>,
        opts: OpenOptions,
    ) -> Result<Document, Error> {
        let _span = open_span("", Some(format)).entered();
        open_detected(format, data, "", opts)
    }

    /// Reads all of `r` and opens it as [`Document::open_bytes`] does.
    pub fn open_reader(mut r: impl std::io::Read, opts: OpenOptions) -> Result<Document, Error> {
        let mut data = Vec::new();
        r.read_to_end(&mut data).map_err(Repr::ReadInput)?;
        Document::open_bytes(data, opts)
    }

    /// Opens an HTML file. Linked resources and fonts come from the
    /// directory of the file (options can replace them).
    pub fn open_html_file(path: &str, opts: OpenOptions) -> Result<Document, Error> {
        let _span = open_span(path, Some(Format::Html)).entered();
        let data = read_file(path)?;
        html_document(&data, with_dir(opts, &dir_of(path)))
    }

    /// Opens HTML from bytes.
    pub fn open_html_bytes(data: &[u8], opts: OpenOptions) -> Result<Document, Error> {
        let _span = open_span("", Some(Format::Html)).entered();
        html_document(data, opts)
    }

    /// The format of the source.
    pub fn format(&self) -> Format {
        self.format
    }

    /// The count of pages.
    pub fn page_count(&self) -> usize {
        match &self.renderer {
            Renderer::Pdf { doc, .. } => doc.page_count(),
            Renderer::Reflow { pages, .. } => pages.pages.len(),
        }
    }

    /// The index of each page, in order.
    pub fn all_pages(&self) -> Vec<usize> {
        (0..self.page_count()).collect()
    }

    /// The size of a page in points, after `/Rotate`.
    pub fn page_size(&self, index: usize) -> Result<(f64, f64), Error> {
        self.renderer_page_size(index)
            .map_err(|e| e.context(Op::PageSize(index)))
    }

    fn renderer_page_size(&self, index: usize) -> Result<(f64, f64), Error> {
        match &self.renderer {
            Renderer::Pdf { doc, .. } => {
                let page = pdf_page(doc, index)?;
                let (mut w, mut h) = (page.media_box.width(), page.media_box.height());
                if !(w > 0.0 && h > 0.0) || w == f64::INFINITY || h == f64::INFINITY {
                    return Err(Repr::MediaBox {
                        index,
                        width: w,
                        height: h,
                    }
                    .into());
                }
                if page.rotate == 90 || page.rotate == 270 {
                    (w, h) = (h, w);
                }
                Ok((w, h))
            }
            Renderer::Reflow { pages, .. } => {
                let page = pages
                    .pages
                    .get(index)
                    .ok_or_else(|| page_out_of_range(index, pages.pages.len()))?;
                Ok((page.width_pt, page.height_pt))
            }
        }
    }

    /// The options with the DPI that fits the page in the largest raster.
    fn fit_raster(&self, index: usize, opts: &RasterOptions) -> Result<RasterOptions, Error> {
        let mut opts = opts.clone();
        if opts.max_width_px.is_none() && opts.max_height_px.is_none() {
            return Ok(opts);
        }
        let (w_pt, h_pt) = self.renderer_page_size(index)?;
        let max_w = opts.max_width_px.map(|n| f64::from(n.get()));
        let max_h = opts.max_height_px.map(|n| f64::from(n.get()));
        let mut scale = f64::INFINITY;
        if let Some(max_w) = max_w {
            scale = max_w / w_pt;
        }
        if let Some(max_h) = max_h {
            scale = scale.min(max_h / h_pt);
        }
        if let Some(dpi) = opts.dpi.filter(|&d| d > 0.0 && d / 72.0 < scale) {
            scale = dpi / 72.0;
        }
        // A product can round up past the limit; step down until it fits.
        let over = |size: f64, max: Option<f64>, scale: f64| {
            max.is_some_and(|max| (size * scale).ceil() > max)
        };
        for _ in 0..4 {
            if !over(w_pt, max_w, scale) && !over(h_pt, max_h, scale) {
                break;
            }
            scale = scale.next_down();
        }
        opts.dpi = Some(scale * 72.0);
        opts.max_width_px = None;
        opts.max_height_px = None;
        Ok(opts)
    }

    /// Rasterizes one page as a premultiplied RGBA image.
    pub fn rasterize_page(&self, index: usize, opts: &RasterOptions) -> Result<Pixmap, Error> {
        let _span = tracing::info_span!(
            "omnidoc.rasterize",
            format = %self.format,
            page = index,
            dpi = tracing::field::Empty
        )
        .entered();
        let mut opts = self
            .fit_raster(index, opts)
            .map_err(|e| e.context(Op::Rasterize(index)))?;
        if opts.dpi_unset() && self.is_raster_image() {
            opts.dpi = Some(IMAGE_PAGE_DPI);
        }
        // The dpi that the render uses, after the fit and the image default.
        _span.record("dpi", opts.dpi());
        self.render_page(index, &opts)
            .map_err(|e| e.context(Op::Rasterize(index)))
    }

    /// Rasterizes pages on `opts.workers` threads, in the order
    /// of `indices`.
    pub fn rasterize_pages(&self, indices: &[usize], opts: &RasterOptions) -> Vec<PageResult> {
        let workers = opts
            .workers
            .or_else(|| std::thread::available_parallelism().ok())
            .map_or(1, |n| n.get())
            .min(indices.len());
        let mut results: Vec<Option<Result<Pixmap, Error>>> =
            indices.iter().map(|_| None).collect();
        if workers > 0 {
            let _span = tracing::info_span!(
                "omnidoc.rasterize_pages",
                format = %self.format,
                pages = indices.len(),
                workers
            )
            .entered();
            let trace = omnidoc_render::TraceContext::capture();
            let next = std::sync::atomic::AtomicUsize::new(0);
            let done = std::sync::Mutex::new(&mut results);
            std::thread::scope(|s| {
                for _ in 0..workers {
                    s.spawn(|| {
                        trace.run(|| loop {
                            let pos = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&index) = indices.get(pos) else {
                                break;
                            };
                            let image = self.rasterize_page(index, opts);
                            done.lock().unwrap_or_else(|e| e.into_inner())[pos] = Some(image);
                        });
                    });
                }
            });
        }
        indices
            .iter()
            .zip(results)
            .map(|(&index, image)| PageResult {
                index,
                image: image.unwrap_or_else(|| Err(Repr::NotRun(index).into())),
            })
            .collect()
    }

    fn render_page(&self, index: usize, opts: &RasterOptions) -> Result<Pixmap, Error> {
        match &self.renderer {
            Renderer::Pdf { doc, images, .. } => {
                let page = pdf_page(doc, index)?;
                omnidoc_raster::render_page(
                    doc,
                    page,
                    &omnidoc_raster::Options {
                        dpi: Some(opts.dpi()),
                        background: opts.background,
                        font_provider: opts.font_provider(),
                        jbig2_dictionary_bytes: Some(images.jbig2_dictionary_bytes),
                    },
                )
                .map_err(|e| Repr::Raster(e).into())
            }
            Renderer::Reflow { pages, .. } => {
                let page = pages
                    .pages
                    .get(index)
                    .ok_or_else(|| page_out_of_range(index, pages.pages.len()))?;
                let (w, h, scale) = reflow_page_pixels(page.width_pt, page.height_pt, opts)?;
                let mut background = opts.background.unwrap_or(Rgba8::new(255, 255, 255, 255));
                if pages.canvas_background.a != 0 {
                    background = pages.canvas_background;
                }
                let mut dev = RasterDevice::new(w, h, background).ok_or(Repr::Device {
                    width: w,
                    height: h,
                })?;
                paint_page(&mut dev, page, Matrix::scale(scale, scale));
                Ok(dev.finish())
            }
        }
    }
}

/// The options of [`Document::write_pdf`].
///
/// Bundled fonts are an option of [`OpenOptions`] only: the layout is made
/// when the document opens.
#[derive(Clone, Default)]
pub struct PdfOptions {
    /// The page size in points. When it is `None` (or not above 0), each
    /// page has the size of its layout page.
    pub page_width_pt: Option<f64>,
    /// When set, a taller layout page is cut into pages of this height.
    pub page_height_pt: Option<f64>,
    /// The content margin when the height is set: 36 (half an inch) if
    /// `None`; a negative value is 0.
    pub margin_pt: Option<f64>,
    /// The `/Title` of the document information; none if `None`.
    pub title: Option<String>,
    /// The threads that paint the pages; the number of processors if
    /// `None`.
    pub workers: Option<NonZeroUsize>,
    /// Read only by a conversion ([`crate::convert`]): the input is laid
    /// out for print media (`@media print`). [`Document::write_pdf`] does
    /// not read it (the layout is made when the document opens).
    pub print: bool,
}

impl Document {
    /// Writes a reflow document (anything that the CSS engine laid
    /// out) as a PDF with selectable text. A PDF has no layout to write
    /// again, and gives [`ErrorKind::NoStructure`].
    pub fn write_pdf(&self, out: &mut dyn std::io::Write, opts: &PdfOptions) -> Result<(), Error> {
        let _span = tracing::info_span!("omnidoc.write", to = "pdf").entered();
        let Renderer::Reflow { pages, .. } = &self.renderer else {
            return Err(Repr::NoStructure(Format::Pdf).into());
        };
        let margin = opts.margin_pt.map_or(36.0, |m| m.max(0.0));
        omnidoc_pdfwrite::write_document(
            out,
            pages,
            &omnidoc_pdfwrite::Options {
                page_width_pt: opts.page_width_pt,
                page_height_pt: opts.page_height_pt,
                margin_pt: margin,
                title: opts.title.clone(),
                workers: opts.workers,
            },
        )
        .map_err(|e| Repr::PdfWrite(e).into())
    }
}

/// The options of [`Document::write_svg`].
#[derive(Clone, Default)]
pub struct SvgOptions {
    /// User units for each point; 1 if `None` (or a value that is not above
    /// 0, or not finite). It sets the size of the document only.
    pub scale: Option<f64>,
    /// Fills the page before the content. `None` leaves it transparent. A
    /// background that the document propagates to the canvas takes
    /// precedence.
    pub background: Option<Rgba8>,
    /// The root `<title>`; none if `None`.
    pub title: Option<String>,
    /// The page that a conversion writes (an output holds one SVG
    /// document). [`Document::write_svg`] takes its page as a parameter.
    pub page: usize,
    /// The fonts of the glyph outlines, as in [`RasterOptions`].
    pub font_provider: Option<Arc<dyn omnidoc_font::Provider>>,
    pub bundled_fonts: bool,
}

impl Document {
    /// Writes page `index` as an SVG document of paths, clips,
    /// masks and gradients, with glyphs as outlines.
    ///
    /// The markup is written to `out` while the page is painted. After an
    /// error of the paint, `out` holds the start of the document.
    pub fn write_svg(
        &self,
        out: &mut dyn std::io::Write,
        index: usize,
        opts: &SvgOptions,
    ) -> Result<(), Error> {
        let _span = tracing::info_span!("omnidoc.write", to = "svg", page = index).entered();
        let (w_pt, h_pt) = self
            .renderer_page_size(index)
            .map_err(|e| e.context(Op::WriteSvg))?;
        let scale = opts
            .scale
            .filter(|s| *s > 0.0 && s.is_finite())
            .unwrap_or(1.0);
        let (fw, fh) = ((w_pt * scale).ceil(), (h_pt * scale).ceil());
        if !(fw >= 1.0 && fh >= 1.0 && fw <= f64::from(u32::MAX) && fh <= f64::from(u32::MAX)) {
            return Err(Repr::SvgPageSize {
                width: fw,
                height: fh,
            }
            .into());
        }
        let mut background = opts.background;
        if let Renderer::Reflow { pages, .. } = &self.renderer {
            if pages.canvas_background.a != 0 {
                background = Some(pages.canvas_background);
            }
        }
        let header = crate::svgwrite::Options {
            background,
            title: opts.title.clone(),
        };
        let mut dev = crate::svgwrite::SvgDevice::new(out, fw as u32, fh as u32, &header);
        // One bad page must not stop a batch, and an SVG that stops part way
        // looks like a correct sparse page: report the fault as an error.
        // The guard stays: `SvgDevice` rasterizes masks and offscreen groups
        // with `vello_cpu`, which has no fallible paint API and asserts inside
        // it.
        let painted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.paint_vector(index, &mut dev, scale, opts)
        }));
        let fault = match painted {
            Ok(Ok(())) => None,
            Ok(Err(e)) => return Err(e.context(Op::WriteSvgPage(index))),
            Err(p) => Some(
                p.downcast_ref::<&str>()
                    .map(|s| (*s).to_string())
                    .or_else(|| p.downcast_ref::<String>().cloned())
                    .unwrap_or_default(),
            ),
        };
        if let Some(msg) = fault {
            tracing::warn!("svgwrite: recovered from panic painting page {index}: {msg}");
            return Err(Repr::Panic {
                index,
                message: msg,
            }
            .into());
        }
        dev.finish().map_err(|source| {
            Repr::Output {
                format: Format::Svg,
                source,
            }
            .into()
        })
    }

    /// Paints the content of a page on any device.
    fn paint_vector(
        &self,
        index: usize,
        dev: &mut dyn omnidoc_render::Device,
        scale: f64,
        opts: &SvgOptions,
    ) -> Result<(), Error> {
        match &self.renderer {
            Renderer::Pdf { doc, images, .. } => {
                let page = pdf_page(doc, index)?;
                let raster = RasterOptions {
                    font_provider: opts.font_provider.clone(),
                    bundled_fonts: opts.bundled_fonts,
                    ..RasterOptions::default()
                };
                omnidoc_raster::run_page(
                    doc,
                    page,
                    dev,
                    scale,
                    &omnidoc_raster::Options {
                        dpi: Some(scale * 72.0),
                        background: None,
                        font_provider: raster.font_provider(),
                        jbig2_dictionary_bytes: Some(images.jbig2_dictionary_bytes),
                    },
                );
                Ok(())
            }
            Renderer::Reflow { pages, .. } => {
                let page = pages
                    .pages
                    .get(index)
                    .ok_or_else(|| page_out_of_range(index, pages.pages.len()))?;
                paint_page(dev, page, Matrix::scale(scale, scale));
                Ok(())
            }
        }
    }
}

/// The resolution at which the page of an image document has the pixel size
/// of the image (the page is one point for each pixel).
const IMAGE_PAGE_DPI: f64 = 72.0;

/// The raster size in pixels of a reflow page, and the scale from points.
fn reflow_page_pixels(
    w_pt: f64,
    h_pt: f64,
    opts: &RasterOptions,
) -> Result<(u32, u32, f64), Error> {
    let scale = opts.dpi() / 72.0;
    let (fw, fh) = ((w_pt * scale).ceil(), (h_pt * scale).ceil());
    if !fw.is_finite() || !fh.is_finite() {
        return Err(Repr::ScaledSize {
            width: fw,
            height: fh,
        }
        .into());
    }
    if fw * fh > MAX_RASTER_PIXELS {
        return Err(Repr::PageTooLarge {
            width: fw,
            height: fh,
            limit: MAX_RASTER_PIXELS as u64,
        }
        .into());
    }
    // A side of 0 or less gives a raster of one pixel.
    let (w, h) = (fw as i64, fh as i64);
    if w <= 0 || h <= 0 {
        return Ok((1, 1, scale));
    }
    Ok((w as u32, h as u32, scale))
}

fn pdf_page(doc: &omnidoc_pdf::Document, index: usize) -> Result<&omnidoc_pdf::Page, Error> {
    doc.page(index)
        .ok_or_else(|| page_out_of_range(index, doc.page_count()))
}

/// The font provider when the caller gives none: the fonts in the
/// directory of the document, then (unless `bundled_fonts`) the fonts of
/// the operating system. So an HTML, Markdown or DOCX file finds an
/// installed font too (rule `os-fonts-with-dir`, `docs/port/PORTING.md`).
fn default_font_provider(opts: &OpenOptions) -> Option<Arc<dyn SystemFontProvider>> {
    let mut chain: Vec<Arc<dyn SystemFontProvider>> = Vec::new();
    if let Some(dir) = &opts.doc_font_dir {
        chain.push(Arc::new(DiskFontProvider { dir: dir.into() }));
    }
    if !opts.bundled_fonts {
        chain.push(Arc::new(OsFontProvider::new()));
    }
    match chain.len() {
        0 => None,
        1 => chain.pop(),
        _ => Some(Arc::new(ChainFontProvider(chain))),
    }
}

/// The loader and font provider of a directory, before the options of the
/// caller: an option that the caller sets wins.
fn with_dir(mut opts: OpenOptions, dir: &str) -> OpenOptions {
    if opts.loader.is_none() {
        opts.loader = Some(Arc::new(DirLoader { base: dir.into() }));
    }
    if opts.sys.is_none() {
        opts.doc_font_dir = Some(dir.into());
    }
    opts
}

/// Opens `data` as `format`. `dir` is the directory of the source file
/// ("" for bytes); it gives linked resources and fonts.
pub(crate) fn open_detected(
    format: Format,
    data: Vec<u8>,
    dir: &str,
    opts: OpenOptions,
) -> Result<Document, Error> {
    match format {
        Format::Pdf => {
            let doc = omnidoc_pdf::Document::parse(data).map_err(Repr::Pdf)?;
            Ok(Document {
                renderer: Renderer::Pdf {
                    doc: Arc::new(doc),
                    root: std::sync::OnceLock::new(),
                    images: crate::extract::ImageLimits {
                        pixels: opts.image_pixel_limit,
                        jbig2_dictionary_bytes: opts.jbig2_dictionary_bytes,
                    },
                },
                format: Format::Pdf,
            })
        }
        Format::Html => {
            let opts = if dir.is_empty() {
                opts
            } else {
                with_dir(opts, dir)
            };
            html_document(&data, opts)
        }
        Format::Markdown => {
            let opts = if dir.is_empty() {
                opts
            } else {
                with_dir(opts, dir)
            };
            let html = crate::markdown::to_html(&data).map_err(Repr::Markdown)?;
            html_document(&html, opts).map(|d| d.with_format(format))
        }
        Format::Text => {
            let opts = if dir.is_empty() {
                opts
            } else {
                with_dir(opts, dir)
            };
            html_document(&frontends::text_to_html(&data), opts).map(|d| d.with_format(format))
        }
        Format::Csv | Format::Tsv => {
            let opts = if dir.is_empty() {
                opts
            } else {
                with_dir(opts, dir)
            };
            let comma = if format == Format::Csv { b',' } else { b'\t' };
            // Each row is padded to the widest, and each place is a
            // bordered cell of the layout, as for a sheet. The read stops
            // past the budget in fields.
            let limit = opts.sheet_cell_budget;
            let over = |rows, cols| {
                let source = omnidoc_xlsx::Error::GridTooLarge { rows, cols, limit };
                Error::from(Repr::Separated { format, source })
            };
            let rows = frontends::parse_separated_values(&data, comma, limit)
                .map_err(|(rows, cols)| over(rows, cols))?;
            let cols = frontends::rows_width(&rows);
            if rows.len().saturating_mul(cols) > limit {
                return Err(over(rows.len(), cols));
            }
            html_document(&frontends::rows_to_html(&rows), opts).map(|d| d.with_format(format))
        }
        Format::Xlsx | Format::Xls => {
            let opts = if dir.is_empty() {
                opts
            } else {
                with_dir(opts, dir)
            };
            let html = if format == Format::Xlsx {
                crate::xlsx::workbook_html(&data, &opts.sheets, opts.sheet_cell_budget)?
            } else {
                crate::xlsx::xls_workbook_html(&data, &opts.sheets, opts.sheet_cell_budget)?
            };
            html_document(&html, opts).map(|d| d.with_format(format))
        }
        Format::Rtf => {
            let html = crate::rtf::to_html(&data).map_err(Repr::Rtf)?;
            let opts = if dir.is_empty() {
                opts
            } else {
                with_dir(opts, dir)
            };
            html_document(&html, opts).map(|d| d.with_format(format))
        }
        Format::Docx => {
            let doc = omnidoc_docx::Document::open_bytes(&data).map_err(Repr::Docx)?;
            Ok(docx_document(&doc))
        }
        Format::Pptx => {
            let pres = crate::pptx::Presentation::open_bytes(&data).map_err(Repr::Pptx)?;
            let html = crate::pptx::presentation_to_html(&pres);
            // The slide size is the page size; a size of the caller wins.
            let opts = if dir.is_empty() {
                opts
            } else {
                with_dir(opts, dir)
            };
            let opts = opts.with_page_size_first(pres.slide_w_pt, pres.slide_h_pt);
            html_document(&html, opts).map(|d| d.with_format(format))
        }
        Format::Epub => {
            // The resources of a book are in its container, so the loader
            // of the directory is not used; a loader of the caller wins.
            let book = crate::epub::Book::open_bytes(&data).map_err(Repr::Epub)?;
            let html = crate::epub::book_to_html(&book);
            let opts = if opts.loader.is_none() {
                opts.resource_loader(Arc::new(crate::epub::EpubLoader(Arc::new(book))))
            } else {
                opts
            };
            html_document(&html, opts).map(|d| d.with_format(format))
        }
        Format::Png | Format::Jpeg | Format::Heic | Format::WebP => {
            let (format, w, h, html) = frontends::image_html(&data)?;
            let opts = opts.with_page_size_only(f64::from(w), f64::from(h));
            html_document(&html, opts).map(|d| d.with_format(format))
        }
        Format::Svg => {
            let opts = if dir.is_empty() {
                opts
            } else {
                with_dir(opts, dir)
            };
            Ok(Document {
                renderer: Renderer::Reflow {
                    pages: frontends::svg_pages(&data, opts.loader.as_deref())?,
                    root: None,
                    loader: None,
                },
                format: Format::Svg,
            })
        }
        Format::Odt | Format::Ods | Format::Odp => {
            // The resources of a package are in it (the pictures are data:
            // URLs), so the loader of the directory is not used, as for an
            // EPUB; a loader of the caller is kept.
            let odf = crate::odf::to_html(&data, format).map_err(Repr::Odf)?;
            // The page size of a presentation; a size of the caller wins.
            let opts = match odf.page_size_pt {
                Some((w, h)) => opts.with_page_size_first(w, h),
                None => opts,
            };
            html_document(&odf.html, opts).map(|d| d.with_format(format))
        }
        Format::Unknown => Err(Repr::Undetected.into()),
    }
}

/// The pages of `layout`, or one empty `w` × `h` page and a log event when
/// it panics. The guard is needed: the line layout calls `unicode_bidi`,
/// whose reordering asserts its line range, and `harfrust`, whose lookups
/// unwrap inside `shape`.
fn layout_or_empty_page(w: f64, h: f64, layout: impl FnOnce() -> Pages) -> Pages {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(layout)).unwrap_or_else(|p| {
        let what = p
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        tracing::warn!("css layout: recovered from panic: {what}");
        Pages {
            pages: vec![omnidoc_layout::Page {
                width_pt: w,
                height_pt: h,
                items: Vec::new(),
            }],
            canvas_background: Rgba8::default(),
        }
    })
}

/// The laid-out pages and the structure tree of a document, for the tests
/// of a lowering.
#[cfg(test)]
impl Document {
    pub(crate) fn test_pages(&self) -> &[omnidoc_layout::Page] {
        match &self.renderer {
            Renderer::Reflow { pages, .. } => &pages.pages,
            Renderer::Pdf { .. } => &[],
        }
    }

    pub(crate) fn test_root(&self) -> Option<&BoxNode> {
        match &self.renderer {
            Renderer::Reflow { root, .. } => root.as_deref(),
            Renderer::Pdf { .. } => None,
        }
    }
}

/// A DOCX document: the boxes of the document, laid out on the pages of
/// its section with the bundled fonts only.
pub(crate) fn docx_document(doc: &omnidoc_docx::Document) -> Document {
    let resolver = crate::docx::Resolver::new(doc);
    let loader = Arc::new(crate::docx::media_loader(doc));
    let faces = Arc::new(FaceCache::new());
    let mut pages = Pages::default();
    let mut combined: Option<BoxNode> = None;
    let (mut header, mut footer) = ("", "");
    let lowered = crate::docx::lower_sections(doc, &resolver);
    let footnotes = omnidoc_layout_css::FootnoteArea {
        separator: Some(&lowered.foot_separator),
        continuation: Some(&lowered.foot_continuation),
    };
    for (s, mut root) in lowered.sections {
        if !s.header_ref_default.is_empty() {
            header = &s.header_ref_default;
        }
        if !s.footer_ref_default.is_empty() {
            footer = &s.footer_ref_default;
        }
        let running = crate::docx::lower_running(doc, &resolver, header, footer);
        let (w, h) = (s.page_w.points(), s.page_h.points());
        let cfg = PagedConfig {
            paged: true,
            fallback_w: w,
            fallback_h: h,
            explicit_size: false,
            pages: crate::docx::page_sheet(
                s,
                running.contains_key(crate::docx::RUNNING_HEADER),
                running.contains_key(crate::docx::RUNNING_FOOTER),
            ),
            running: Some(&running),
            footnotes,
        };
        if let Some(previous) = pages.pages.last() {
            let next_is_odd = pages.pages.len().is_multiple_of(2);
            if (next_is_odd && s.break_type == "evenPage")
                || (!next_is_odd && s.break_type == "oddPage")
            {
                pages.pages.push(omnidoc_layout::Page {
                    width_pt: previous.width_pt,
                    height_pt: previous.height_pt,
                    items: Vec::new(),
                });
            }
        }
        let section = layout_or_empty_page(w, h, || {
            Engine::new(faces.clone(), Some(&*loader)).layout_paged_doc(&root, &cfg)
        });
        pages.pages.extend(section.pages);
        if let Some(all) = &mut combined {
            all.children[0]
                .children
                .append(&mut root.children[0].children);
        } else {
            combined = Some(root);
        }
    }
    // The writers have the footnotes after the body, before the endnotes
    // and the comments.
    if let Some(body) = combined.as_mut().and_then(|r| r.children.first_mut()) {
        let at = body.children.len().saturating_sub(lowered.end_len);
        body.children.splice(at..at, lowered.foot_list);
    }
    Document {
        renderer: Renderer::Reflow {
            pages,
            root: combined.map(Box::new),
            loader: Some(loader),
        },
        format: Format::Docx,
    }
}

/// An HTML document: parse, boxes, fonts, layout.
fn html_document(data: &[u8], opts: OpenOptions) -> Result<Document, Error> {
    let doc = omnidoc_html::Document::parse(data).map_err(Repr::Html)?;
    let loader = opts.loader.clone();
    let mut tree = build(&doc, loader.as_deref(), opts.media);
    let canvas = propagate_canvas_background(&mut tree.root);
    let sys = match &opts.sys {
        Some(s) => Some(s.clone()),
        None => default_font_provider(&opts),
    };
    let faces = Arc::new(FaceCache::with_fonts(&tree.faces, loader.clone(), sys));
    faces.set_provider_budget(opts.installed_font_budget);
    if let Some(dir) = &opts.fallback_font_dir {
        faces.set_fallback_dir(dir.as_str());
    }
    let cfg = PagedConfig {
        paged: opts.paged,
        fallback_w: opts.viewport_pt,
        fallback_h: opts.page_height_pt,
        explicit_size: opts.explicit_size,
        pages: tree.pages.clone(),
        running: Some(&tree.running),
        ..PagedConfig::default()
    };
    let h = if opts.paged { opts.page_height_pt } else { 0.0 };
    let mut pages = layout_or_empty_page(opts.viewport_pt, h, || {
        let mut engine = Engine::new(faces.clone(), loader.as_deref());
        engine.set_author_sheets(tree.author_sheets.clone());
        engine.layout_paged_doc(&tree.root, &cfg)
    });
    pages.canvas_background = canvas;
    Ok(Document {
        renderer: Renderer::Reflow {
            pages,
            root: Some(Box::new(tree.root)),
            loader,
        },
        format: Format::Html,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ConvertOptions;

    /// A PDF of one scanned page: one JBIG2 image of 2550 x 3305 pixels.
    fn scan_pdf(opts: OpenOptions) -> Document {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/external/pdf/jbig2-scan.pdf"
        );
        let data = std::fs::read(path).unwrap();
        Document::open_bytes_as(Format::Pdf, data, opts).unwrap()
    }

    /// The lazy `src` of each image box under `b`.
    fn lazy_srcs(b: &BoxNode, out: &mut Vec<omnidoc_layout_css::LazySrc>) {
        if let Some(src) = b.replaced.as_ref().and_then(|r| r.lazy_src.clone()) {
            out.push(src);
        }
        for c in &b.children {
            lazy_srcs(c, out);
        }
    }

    // The text writer drops images, so the images of a PDF are not decoded
    // for it; the Markdown writer decodes and encodes them when it asks.
    #[test]
    fn a_pdf_written_as_text_does_not_decode_its_images() {
        let doc = scan_pdf(OpenOptions::new());
        let mut out = Vec::new();
        doc.write(&mut out, Format::Text, &ConvertOptions::default())
            .unwrap();
        let mut srcs = Vec::new();
        lazy_srcs(doc.structure_root(Format::Text).unwrap(), &mut srcs);
        assert_eq!(srcs.len(), 1);
        assert!(!srcs[0].is_made(), "the text writer decoded the image");
        let mut md = Vec::new();
        doc.write(&mut md, Format::Markdown, &ConvertOptions::default())
            .unwrap();
        assert!(srcs[0].is_made());
        assert!(String::from_utf8_lossy(&md).contains("](data:image/png;base64,"));
    }

    // The limit is checked against the declared size, before any decode.
    #[test]
    fn a_pdf_image_over_the_pixel_limit_is_dropped_with_a_warning() {
        let (doc, logs) = omnidoc_testlog::messages(|| {
            let doc = scan_pdf(OpenOptions::new().image_pixel_limit(8_000_000));
            doc.structure_root(Format::Html).unwrap();
            doc
        });
        let mut srcs = Vec::new();
        lazy_srcs(doc.structure_root(Format::Html).unwrap(), &mut srcs);
        assert!(srcs.is_empty(), "{srcs:?}");
        assert_eq!(doc.decode_images(), 0);
        let want = "of 2550 x 3305 pixels is over the image pixel limit of 8000000 pixels";
        assert!(logs.iter().any(|m| m.contains(want)), "{logs:?}");
        assert_eq!(scan_pdf(OpenOptions::new()).decode_images(), 1);
    }

    // open_pdf-5: jbig2-scan.pdf cut short in its symbol dictionary, which
    // decodes symbols past the end of its data until the memory limit of the
    // JBIG2 decoder: four page bitmaps of 2550 x 3305 (80 words a row) and
    // the dictionary allowance. The option reaches the decode of the
    // structure and of the raster page.
    #[test]
    fn the_jbig2_dictionary_allowance_reaches_the_decoders() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fuzz_regressions/open_pdf-5.bin"
        );
        let data = std::fs::read(path).unwrap();
        let page_bitmaps = 4 * 80 * 4 * 3305;
        for (bytes, opts) in [
            (1 << 20, OpenOptions::new().jbig2_dictionary_bytes(1 << 20)),
            (32 << 20, OpenOptions::new()),
        ] {
            let doc = Document::open_bytes_as(Format::Pdf, data.clone(), opts).unwrap();
            let want = format!("memory limit of {} bytes", page_bitmaps + bytes);
            let (decoded, logs) = omnidoc_testlog::messages(|| doc.decode_images());
            assert_eq!(decoded, 0);
            assert!(logs.iter().any(|m| m.contains(&want)), "{want}: {logs:?}");
            let raster = RasterOptions {
                dpi: Some(10.0),
                ..RasterOptions::default()
            };
            let (_, logs) = omnidoc_testlog::messages(|| doc.rasterize_page(0, &raster));
            assert!(logs.iter().any(|m| m.contains(&want)), "{want}: {logs:?}");
        }
    }

    // An image whose lazy src cannot be made (here its JBIG2 decode passes
    // the memory limit) is logged where it fails; the DOCX, RTF and PPTX
    // writers keep its alt text with no second warning, and the DOCX body
    // has no empty paragraph for it.
    #[test]
    fn a_failed_lazy_image_is_not_logged_again_by_the_writers() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fuzz_regressions/open_pdf-5.bin"
        );
        let doc = Document::open_bytes_as(
            Format::Pdf,
            std::fs::read(path).unwrap(),
            OpenOptions::new(),
        )
        .unwrap();
        for to in [Format::Docx, Format::Rtf, Format::Pptx] {
            let mut out = Vec::new();
            let (res, logs) =
                omnidoc_testlog::messages(|| doc.write(&mut out, to, &ConvertOptions::default()));
            res.unwrap();
            let again = logs.iter().find(|m| m.contains("image with no src"));
            assert_eq!(again, None, "{to}: {logs:?}");
            if to == Format::Docx {
                let zip = omnidoc_zip::Archive::new(&out).unwrap();
                let part = zip.files.iter().find(|f| f.name == b"word/document.xml");
                let xml = zip.read(part.unwrap(), 1 << 24).unwrap();
                // The paragraph of the failed image is empty, and the
                // writer leaves it out.
                let xml = String::from_utf8_lossy(&xml);
                assert!(!xml.contains("<w:p>") && !xml.contains("<w:p "), "{xml}");
            }
        }
    }

    #[test]
    fn odf_input_that_is_not_a_zip_is_a_read_error() {
        for format in [Format::Odt, Format::Ods, Format::Odp] {
            let err = Document::open_bytes_as(format, b"x".to_vec(), OpenOptions::default())
                .err()
                .map(|e| (e.kind(), e.to_string()));
            assert_eq!(
                err,
                Some((crate::ErrorKind::Other, "read ODF".to_string())),
                "{format}"
            );
        }
    }

    /// The resources of an ODF file are in its package (its pictures are
    /// `data:` URLs), so the folder of the file gives no loader, as for an
    /// EPUB. A loader of the caller is kept.
    #[test]
    fn odf_input_has_no_folder_loader() {
        let (t, d) = omnidoc_zip::dos_time(2026, 12, 18, 0, 0, 0);
        let mut w = omnidoc_zip::Writer::new();
        let parts: [(&[u8], &[u8]); 2] = [
            (b"mimetype", b"application/vnd.oasis.opendocument.text"),
            (
                b"content.xml",
                br#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"><office:body><office:text/></office:body></office:document-content>"#,
            ),
        ];
        for (name, data) in parts {
            w.add_stored(name, data, t, d).unwrap();
        }
        let data = w.finish().unwrap();
        let doc = open_detected(
            Format::Odt,
            data.clone(),
            "/a/folder",
            OpenOptions::default(),
        )
        .unwrap();
        assert!(doc.source_loader().is_none());
        let opts = OpenOptions::default().resource_loader(Arc::new(DataUriLoader));
        let doc = open_detected(Format::Odt, data, "/a/folder", opts).unwrap();
        assert!(doc.source_loader().is_some());
    }

    #[test]
    fn docx_section_breaks_place_each_marker_on_its_own_page() {
        use omnidoc_docx::{
            Block, Document as Docx, ParaChild, Paragraph, ParagraphProps, Run, RunContent,
            SectionProps,
        };
        let portrait = SectionProps::default();
        let landscape = SectionProps {
            page_w: portrait.page_h,
            page_h: portrait.page_w,
            ..portrait.clone()
        };
        for (first, last, kind, expected_text) in [
            (&portrait, &landscape, "", vec!["FIRST", "SECOND"]),
            (&landscape, &portrait, "nextPage", vec!["FIRST", "SECOND"]),
            (&portrait, &portrait, "", vec!["FIRST", "SECOND"]),
            (&portrait, &portrait, "continuous", vec!["FIRSTSECOND"]),
            (&portrait, &portrait, "oddPage", vec!["FIRST", "", "SECOND"]),
        ] {
            let paragraph = |text: &str, section| {
                Block::Paragraph(Paragraph {
                    content: vec![ParaChild::Run(Run {
                        content: RunContent::Text(text.into()),
                        ..Default::default()
                    })],
                    props: ParagraphProps {
                        sect_pr: section,
                        ..Default::default()
                    },
                    kept: None,
                })
            };
            let source = Docx {
                body: vec![
                    paragraph("FIRST", Some(Box::new(first.clone()))),
                    paragraph("SECOND", None),
                ],
                section: SectionProps {
                    break_type: kind.into(),
                    ..last.clone()
                },
                ..Default::default()
            };
            let doc = Document::open_bytes_as(
                Format::Docx,
                source.to_bytes().unwrap(),
                OpenOptions::new().bundled_fonts(),
            )
            .unwrap();
            let Renderer::Reflow { pages, .. } = doc.renderer else {
                panic!("expected reflow pages")
            };
            assert_eq!(pages.pages.len(), expected_text.len(), "{kind}");
            for (i, (page, expected)) in pages.pages.iter().zip(expected_text).enumerate() {
                let s = if i + 1 == pages.pages.len() {
                    last
                } else {
                    first
                };
                assert_eq!(
                    (page.width_pt, page.height_pt),
                    (s.page_w.points(), s.page_h.points())
                );
                let mut text = String::new();
                for item in &page.items {
                    if let omnidoc_layout::Item::Glyph(g) = item {
                        text.extend(g.runes.as_slice());
                    }
                }
                assert_eq!(text, expected, "{kind}, page {i}");
            }
        }
    }

    /// The number of unknown nodes in blocks, at each level.
    fn unknown_nodes(blocks: &[omnidoc_docx::Block]) -> usize {
        use omnidoc_docx::{Block, ParaChild, RunContent};
        fn children(list: &[ParaChild]) -> usize {
            list.iter()
                .map(|c| match c {
                    ParaChild::Unknown(_) => 1,
                    ParaChild::Run(r) => usize::from(matches!(r.content, RunContent::Unknown(_))),
                    ParaChild::Revision(r) => children(&r.content),
                    ParaChild::Hyperlink(h) => h
                        .runs
                        .iter()
                        .filter(|r| matches!(r.content, RunContent::Unknown(_)))
                        .count(),
                    _ => 0,
                })
                .sum()
        }
        blocks
            .iter()
            .map(|b| match b {
                Block::Unknown(_) => 1,
                Block::Paragraph(p) => children(&p.content),
                Block::Table(t) => t
                    .rows
                    .iter()
                    .flat_map(|r| &r.cells)
                    .map(|c| unknown_nodes(&c.blocks))
                    .sum(),
            })
            .sum()
    }

    /// A list of two items with an unknown element between them, one in an
    /// item, and one in a run between two runs.
    fn list_with_unknown_nodes() -> Vec<u8> {
        use omnidoc_docx::{
            Block, Document as Docx, NumFmt, NumInstance, NumLevel, Numbering, ParaChild,
            Paragraph, ParagraphProps, Run, RunContent,
        };
        let item = |text: &str| {
            Block::Paragraph(Paragraph {
                props: ParagraphProps {
                    num_id: Some(1),
                    ..Default::default()
                },
                content: vec![ParaChild::Run(Run {
                    content: RunContent::Text(text.into()),
                    ..Default::default()
                })],
                kept: None,
            })
        };
        let level = NumLevel {
            format: NumFmt::Decimal,
            text: "%1.".into(),
            ..Default::default()
        };
        let source = Docx {
            body: vec![item("Alpha Beta"), item("Gamma")],
            numbering: Some(Numbering {
                abstract_nums: [(0, [(0, level)].into())].into(),
                instances: [(
                    1,
                    NumInstance {
                        abstract_id: Some(0),
                        overrides: Default::default(),
                    },
                )]
                .into(),
            }),
            ..Default::default()
        };
        let data = source.to_bytes().unwrap();
        let zip = omnidoc_zip::Archive::new(&data).unwrap();
        let (time, date) = omnidoc_zip::dos_time(2000, 1, 1, 0, 0, 0);
        let mut w = omnidoc_zip::Writer::new();
        for f in &zip.files {
            let mut part = zip.read(f, 1 << 24).unwrap();
            if f.name == b"word/document.xml" {
                let xml = String::from_utf8(part)
                    .unwrap()
                    .replacen(
                        "Alpha Beta</w:t></w:r>",
                        "Alpha</w:t></w:r><w:r><w:lastRenderedPageBreak/></w:r><w:r><w:t xml:space=\"preserve\"> Beta</w:t></w:r>",
                        1,
                    )
                    .replacen(
                        "</w:p><w:p>",
                        "<x:mark xmlns:x=\"urn:x\"/></w:p><w:bookmarkStart w:id=\"0\" w:name=\"b\"/><w:p>",
                        1,
                    );
                part = xml.into_bytes();
            }
            w.add_deflated(&f.name, &part, time, date).unwrap();
        }
        w.finish().unwrap()
    }

    // The layout skips each unknown node: a document read with
    // `keep_unknown` renders the same pixels as the same document read
    // without it.
    #[test]
    fn the_render_skips_unknown_nodes() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/external/docx");
        let mut inputs = vec![("list".to_string(), list_with_unknown_nodes())];
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "docx"))
            .collect();
        files.sort();
        for p in files {
            inputs.push((p.display().to_string(), std::fs::read(p).unwrap()));
        }
        let opts = RasterOptions {
            dpi: Some(48.0),
            bundled_fonts: true,
            ..Default::default()
        };
        let mut kept = 0;
        for (name, data) in inputs {
            let plain = omnidoc_docx::Document::open_bytes(&data).unwrap();
            let keep = omnidoc_docx::Document::open_bytes_with(
                &data,
                omnidoc_docx::ReadOptions { keep_unknown: true },
            )
            .unwrap();
            assert_eq!(unknown_nodes(&plain.body), 0, "{name}");
            let n = unknown_nodes(&keep.body);
            kept += n;
            let (a, b) = (docx_document(&plain), docx_document(&keep));
            if name == "list" {
                assert_eq!(n, 3, "{name}");
                // Here the unknown nodes split no text, so the boxes are the
                // same too: the list stays one list.
                let boxes = |d: &Document| match &d.renderer {
                    Renderer::Reflow { root, .. } => format!("{root:?}"),
                    _ => panic!("expected reflow pages"),
                };
                assert_eq!(boxes(&a), boxes(&b), "{name}");
            }
            assert_eq!(a.page_count(), b.page_count(), "{name}");
            for i in 0..a.page_count() {
                let (pa, pb) = (
                    a.rasterize_page(i, &opts).unwrap(),
                    b.rasterize_page(i, &opts).unwrap(),
                );
                assert_eq!((pa.width, pa.height), (pb.width, pb.height), "{name} {i}");
                assert!(pa.data == pb.data, "{name}: page {i} differs");
            }
        }
        assert!(kept > 3, "the fixtures have unknown nodes: {kept}");
    }

    // A layout panic of each format (DOCX and HTML use this guard) gives one
    // empty page and a log event, not a silent empty page.
    #[test]
    fn layout_panic_is_logged() {
        let (pages, log) =
            omnidoc_testlog::messages(|| layout_or_empty_page(612.0, 792.0, || panic!("boom")));
        assert_eq!(pages.pages.len(), 1);
        let p = &pages.pages[0];
        assert_eq!((p.width_pt, p.height_pt, p.items.len()), (612.0, 792.0, 0));
        assert_eq!(log, ["css layout: recovered from panic: boom"]);
    }
}
