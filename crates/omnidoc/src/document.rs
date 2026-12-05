//! An open document: its pages, their sizes, and their rasters. Port of Go
//! `omnidoc.go`, `open.go`, the HTML part of `html_backend.go`,
//! `reflow_backend.go` and `pdf_backend.go`.

use std::path::Path;
use std::sync::Arc;

use omnidoc_css::Media;
use omnidoc_gostd::{format_g, quote};
use omnidoc_layout::Pages;
use omnidoc_layout_css::{build, propagate_canvas_background, BoxNode, Engine, PagedConfig};
use omnidoc_layout_font::{
    ChainFontProvider, DiskFontProvider, FaceCache, OsFontProvider, SystemFontProvider,
};
use omnidoc_layout_paint::paint_page;
use omnidoc_raster::RasterDevice;
use omnidoc_render::{Matrix, Pixmap, Rgba8};
use omnidoc_resource::{DirLoader, ResourceLoader};

use crate::detect::detect_format;
use crate::error::{Error, ErrorKind};
use crate::format::Format;
use crate::frontends;

/// A debug logger.
pub type Logf = Arc<dyn Fn(&str) + Send + Sync>;

/// The width of the layout viewport of a document with no size, in CSS
/// pixels (Go `defaultViewportPt`).
const DEFAULT_VIEWPORT_PT: f64 = 1280.0;
/// The US Letter page in CSS pixels (Go `LetterWidthPt`, `LetterHeightPt`).
pub const LETTER_WIDTH_PT: f64 = 816.0;
pub const LETTER_HEIGHT_PT: f64 = 1056.0;
/// The largest raster (Go `maxRasterPixels`).
const MAX_RASTER_PIXELS: f64 = (1u64 << 27) as f64;

/// The options of an open (Go `OpenOption`s).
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
    logf: Option<Logf>,
    media: Media,
    /// Go `WithSheets`: the sheets of an XLSX input.
    sheets: Vec<String>,
    /// The size options in the order of the calls: a frontend that puts a
    /// size before the caller's options (Go `append([]Option{WithPageSize(…)},
    /// opts...)`) replays them.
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
            logf: None,
            media: Media::Screen,
            sheets: Vec::new(),
            size_calls: Vec::new(),
        }
    }
}

impl OpenOptions {
    pub fn new() -> OpenOptions {
        OpenOptions::default()
    }

    /// Go `WithViewportWidth`: the layout width of a document with no page
    /// size. A value of 0 or less is ignored.
    pub fn viewport_width(mut self, px: f64) -> Self {
        self.size_calls.push(SizeCall::Viewport(px));
        if px > 0.0 {
            self.viewport_pt = px;
        }
        self
    }

    /// Go `WithPageSize`: pages of this size, which wins over `@page`.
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

    /// Go `WithDefaultPaged`: US Letter pages unless `@page` gives a size.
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

    /// Go `WithResourceLoader`.
    pub fn resource_loader(mut self, loader: Arc<dyn ResourceLoader>) -> Self {
        self.loader = Some(loader);
        self
    }

    /// Go `WithSystemFontProvider`.
    pub fn system_font_provider(mut self, provider: Arc<dyn SystemFontProvider>) -> Self {
        self.sys = Some(provider);
        self
    }

    /// Go `WithBundledFonts`: no fonts of the operating system.
    pub fn bundled_fonts(mut self) -> Self {
        self.bundled_fonts = true;
        self
    }

    /// Go `WithFallbackFontDir`.
    pub fn fallback_font_dir(mut self, dir: impl Into<String>) -> Self {
        self.fallback_font_dir = Some(dir.into());
        self
    }

    /// Go `WithLogf`.
    pub fn logf(mut self, logf: Logf) -> Self {
        self.logf = Some(logf);
        self
    }

    /// Go `WithSheets`: render only these sheets of an XLSX input, in this
    /// order (a hidden sheet too). A name that no sheet has fails the open
    /// with [`ErrorKind::SheetNotFound`]. An empty list changes nothing.
    pub fn sheets<S: Into<String>>(mut self, names: impl IntoIterator<Item = S>) -> Self {
        let names: Vec<String> = names.into_iter().map(Into::into).collect();
        if !names.is_empty() {
            self.sheets = names;
        }
        self
    }

    /// Go `WithPrintMedia`.
    pub fn print_media(mut self) -> Self {
        self.media = Media::Print;
        self
    }
}

/// The options of a raster (Go `RasterOptions`).
#[derive(Clone, Default)]
pub struct RasterOptions {
    /// The resolution; 150 if it is 0 or less.
    pub dpi: f64,
    /// The page background; opaque white if `None`.
    pub background: Option<Rgba8>,
    /// The threads of `rasterize_pages`; the number of processors if 0.
    pub workers: usize,
    pub logf: Option<Logf>,
    /// The fonts for a PDF font that is not embedded; the fonts of the
    /// operating system if `None` (unless `bundled_fonts`).
    pub font_provider: Option<Arc<dyn omnidoc_font::Provider>>,
    pub bundled_fonts: bool,
    /// The largest raster: the scale is lowered so that the page fits. 0
    /// for no limit.
    pub max_width_px: u32,
    pub max_height_px: u32,
}

impl RasterOptions {
    fn dpi(&self) -> f64 {
        if self.dpi <= 0.0 {
            150.0
        } else {
            self.dpi
        }
    }

    fn font_provider(&self) -> Option<Arc<dyn omnidoc_font::Provider>> {
        if let Some(p) = &self.font_provider {
            return Some(p.clone());
        }
        if self.bundled_fonts {
            return None;
        }
        Some(Arc::new(match &self.logf {
            Some(logf) => {
                let logf = logf.clone();
                OsFontProvider::with_logf(Box::new(move |m: &str| logf(m)))
            }
            None => OsFontProvider::new(),
        }))
    }
}

/// The result of one page of `rasterize_pages`.
pub struct PageResult {
    pub index: usize,
    pub image: Result<Pixmap, Error>,
}

enum Renderer {
    /// `root` is the structure of the PDF, found the first time a writer
    /// asks for it; `logf` is the log function of the open options.
    Pdf {
        doc: Arc<omnidoc_pdf::Document>,
        logf: Option<Logf>,
        root: std::sync::OnceLock<BoxNode>,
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
    /// Go `ConvertOptions.inputOptions`: the options of a conversion first,
    /// then the caller's (which win): a log function that the caller did
    /// not set, bundled fonts, and print media for a PDF output that asks
    /// for it.
    pub(crate) fn with_convert_defaults(
        mut self,
        logf: Option<Logf>,
        bundled_fonts: bool,
        print: bool,
    ) -> OpenOptions {
        if self.logf.is_none() {
            self.logf = logf;
        }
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

    #[cfg(test)]
    pub(crate) fn log_function(&self) -> Option<Logf> {
        self.logf.clone()
    }
}

impl Document {
    fn with_format(mut self, format: Format) -> Document {
        self.format = format;
        self
    }
}

impl Document {
    /// Go `structureRoot`: the box tree of the document for a writer.
    /// Go `reflowResources`: the loader of the source, if it has one.
    pub(crate) fn source_loader(&self) -> Option<&dyn ResourceLoader> {
        match &self.renderer {
            Renderer::Reflow { loader, .. } => loader.as_deref(),
            // The extraction puts the images of a PDF in `data:` URIs.
            Renderer::Pdf { .. } => Some(&DataUriLoader),
        }
    }

    pub(crate) fn structure_root(&self, writer: &str) -> Result<&BoxNode, Error> {
        match &self.renderer {
            Renderer::Reflow {
                root: Some(root), ..
            } => Ok(root),
            Renderer::Reflow { root: None, .. } => Err(Error::new(
                ErrorKind::NoStructure,
                format!("omnidoc: {writer}: document has no convertible structure"),
            )),
            Renderer::Pdf { doc, logf, root } => Ok(root.get_or_init(|| {
                crate::extract::lower(doc, logf, crate::extract::Grouping::Baseline)
            })),
        }
    }
}

/// Go `dataURILoader`: loads `data:` URIs only.
struct DataUriLoader;

impl ResourceLoader for DataUriLoader {
    fn load(
        &self,
        reference: &str,
    ) -> Result<omnidoc_resource::Resource, omnidoc_resource::LoadError> {
        omnidoc_resource::load_data_url(reference)
    }
}

fn page_out_of_range(index: usize, count: usize) -> Error {
    Error::new(
        ErrorKind::PageOutOfRange,
        format!("page index out of range: page index {index} out of range [0,{count})"),
    )
}

pub(crate) fn is_http_url(path: &str) -> bool {
    path.starts_with("http://") || path.starts_with("https://")
}

pub(crate) fn read_file(path: &str) -> Result<Vec<u8>, Error> {
    omnidoc_gostd::os::read_file(path)
        .map_err(|e| Error::other(format!("omnidoc: open {}: {e}", quote(path))))
}

/// Go `filepath.Dir`.
pub(crate) fn dir_of(path: &str) -> String {
    match Path::new(path).parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_string_lossy().into_owned(),
        _ => ".".into(),
    }
}

impl Document {
    /// Go `Open`: a file, with the format from its content and its name.
    pub fn open(path: &str, opts: OpenOptions) -> Result<Document, Error> {
        if is_http_url(path) {
            return Document::open_url(path, opts);
        }
        let data = read_file(path)?;
        let format = detect_format(&data, path);
        open_detected(format, data, &dir_of(path), opts)
    }

    /// Go `OpenURL`: a web page, fetched over HTTP(S). Its stylesheets,
    /// images and fonts are fetched relative to its URL, unless the options
    /// give a loader.
    pub fn open_url(raw_url: &str, opts: OpenOptions) -> Result<Document, Error> {
        if raw_url.is_empty() {
            return Err(Error::other("omnidoc: open url: empty URL"));
        }
        let context = || format!("omnidoc: open url {}", quote(raw_url));
        let u = omnidoc_gostd::url::parse(raw_url)
            .map_err(|e| Error::other(format!("{}: {e}", context())))?;
        if u.scheme != "http" && u.scheme != "https" {
            return Err(Error::new(
                ErrorKind::UnsupportedScheme,
                format!(
                    "{}: unsupported URL scheme ({})",
                    context(),
                    quote(&u.scheme)
                ),
            ));
        }
        let loader = Arc::new(omnidoc_resource::HttpLoader::new(u));
        let data = loader.load("").map_err(|e| {
            let kind = if e.is_not_found() {
                ErrorKind::NotFound
            } else {
                ErrorKind::Other
            };
            Error::new(kind, format!("{}: {e}", context()))
        })?;
        let mut opts = opts;
        if opts.loader.is_none() {
            opts.loader = Some(loader);
        }
        html_document(&data.data, opts)
    }

    /// Go `OpenAs`: a file in a given format.
    pub fn open_as(format: Format, path: &str, opts: OpenOptions) -> Result<Document, Error> {
        if is_http_url(path) {
            if format == Format::Html {
                return Document::open(path, opts);
            }
            return Err(Error::other(format!(
                "omnidoc: open {}: an http(s) URL is fetched as a web page (HTML), not {format}",
                quote(path)
            )));
        }
        let data = read_file(path)?;
        open_detected(format, data, &dir_of(path), opts)
    }

    /// Go `OpenBytes`: the format from the content.
    pub fn open_bytes(data: Vec<u8>, opts: OpenOptions) -> Result<Document, Error> {
        let format = detect_format(&data, "");
        open_detected(format, data, "", opts)
    }

    /// Go `OpenBytesAs`.
    pub fn open_bytes_as(
        format: Format,
        data: Vec<u8>,
        opts: OpenOptions,
    ) -> Result<Document, Error> {
        open_detected(format, data, "", opts)
    }

    /// Go `OpenReader`.
    pub fn open_reader(mut r: impl std::io::Read, opts: OpenOptions) -> Result<Document, Error> {
        let mut data = Vec::new();
        r.read_to_end(&mut data)
            .map_err(|e| Error::other(format!("omnidoc: read input: {e}")))?;
        Document::open_bytes(data, opts)
    }

    /// Go `OpenHTMLFile`: linked resources and fonts come from the
    /// directory of the file (options can replace them).
    pub fn open_html_file(path: &str, opts: OpenOptions) -> Result<Document, Error> {
        let data = omnidoc_gostd::os::read_file(path)
            .map_err(|e| Error::other(format!("omnidoc: open html {}: {e}", quote(path))))?;
        html_document(&data, with_dir(opts, &dir_of(path)))
    }

    /// Go `OpenHTMLBytes`.
    pub fn open_html_bytes(data: &[u8], opts: OpenOptions) -> Result<Document, Error> {
        html_document(data, opts)
    }

    /// The format of the source.
    pub fn format(&self) -> Format {
        self.format
    }

    /// Go `PageCount`.
    pub fn page_count(&self) -> usize {
        match &self.renderer {
            Renderer::Pdf { doc, .. } => doc.page_count(),
            Renderer::Reflow { pages, .. } => pages.pages.len(),
        }
    }

    /// Go `AllPages`.
    pub fn all_pages(&self) -> Vec<usize> {
        (0..self.page_count()).collect()
    }

    /// Go `PageSize`: the size of a page in points, after `/Rotate`.
    pub fn page_size(&self, index: usize) -> Result<(f64, f64), Error> {
        self.renderer_page_size(index)
            .map_err(|e| e.context(format_args!("omnidoc: page size {index}")))
    }

    fn renderer_page_size(&self, index: usize) -> Result<(f64, f64), Error> {
        match &self.renderer {
            Renderer::Pdf { doc, .. } => {
                let page = pdf_page(doc, index)?;
                let (mut w, mut h) = (page.media_box.width(), page.media_box.height());
                if !(w > 0.0 && h > 0.0) || w == f64::INFINITY || h == f64::INFINITY {
                    return Err(Error::other(format!(
                        "page {index}: invalid MediaBox {}x{}",
                        format_g(w),
                        format_g(h)
                    )));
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

    /// Go `fitRaster`: the DPI that fits the page in the largest raster.
    fn fit_raster(&self, index: usize, opts: &RasterOptions) -> Result<RasterOptions, Error> {
        let mut opts = opts.clone();
        if opts.max_width_px == 0 && opts.max_height_px == 0 {
            return Ok(opts);
        }
        let (w_pt, h_pt) = self.renderer_page_size(index)?;
        let (max_w, max_h) = (f64::from(opts.max_width_px), f64::from(opts.max_height_px));
        let mut scale = f64::INFINITY;
        if opts.max_width_px > 0 {
            scale = max_w / w_pt;
        }
        if opts.max_height_px > 0 {
            scale = scale.min(max_h / h_pt);
        }
        if opts.dpi > 0.0 && opts.dpi / 72.0 < scale {
            scale = opts.dpi / 72.0;
        }
        // A product can round up past the limit; step down until it fits.
        for _ in 0..4 {
            let over_w = opts.max_width_px > 0 && (w_pt * scale).ceil() > max_w;
            let over_h = opts.max_height_px > 0 && (h_pt * scale).ceil() > max_h;
            if !over_w && !over_h {
                break;
            }
            scale = scale.next_down();
        }
        opts.dpi = scale * 72.0;
        opts.max_width_px = 0;
        opts.max_height_px = 0;
        Ok(opts)
    }

    /// Go `RasterizePage`: one page as a premultiplied RGBA image.
    pub fn rasterize_page(&self, index: usize, opts: &RasterOptions) -> Result<Pixmap, Error> {
        let context = || format!("omnidoc: rasterize page {index}");
        let opts = self
            .fit_raster(index, opts)
            .map_err(|e| e.context(context()))?;
        self.render_page(index, &opts)
            .map_err(|e| e.context(context()))
    }

    /// Go `RasterizePages`: pages on `opts.workers` threads, in the order
    /// of `indices`.
    pub fn rasterize_pages(&self, indices: &[usize], opts: &RasterOptions) -> Vec<PageResult> {
        let workers = match opts.workers {
            0 => std::thread::available_parallelism().map_or(1, |n| n.get()),
            n => n,
        }
        .min(indices.len());
        let mut results: Vec<Option<Result<Pixmap, Error>>> =
            indices.iter().map(|_| None).collect();
        if workers > 0 {
            let next = std::sync::atomic::AtomicUsize::new(0);
            let done = std::sync::Mutex::new(&mut results);
            std::thread::scope(|s| {
                for _ in 0..workers {
                    s.spawn(|| loop {
                        let pos = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&index) = indices.get(pos) else {
                            break;
                        };
                        let image = self.rasterize_page(index, opts);
                        done.lock().unwrap_or_else(|e| e.into_inner())[pos] = Some(image);
                    });
                }
            });
        }
        indices
            .iter()
            .zip(results)
            .map(|(&index, image)| PageResult {
                index,
                image: image.unwrap_or_else(|| {
                    Err(Error::other(format!(
                        "omnidoc: rasterize page {index}: not run"
                    )))
                }),
            })
            .collect()
    }

    fn render_page(&self, index: usize, opts: &RasterOptions) -> Result<Pixmap, Error> {
        match &self.renderer {
            Renderer::Pdf { doc, .. } => {
                let page = pdf_page(doc, index)?;
                omnidoc_raster::render_page(
                    doc,
                    page,
                    &omnidoc_raster::Options {
                        dpi: opts.dpi(),
                        background: opts.background,
                        logf: opts.logf.clone(),
                        font_provider: opts.font_provider(),
                    },
                )
                .map_err(|e| Error::other(e.to_string()))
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
                let mut dev = RasterDevice::new(w, h, background)
                    .ok_or_else(|| Error::other(format!("omnidoc: page too large ({w}x{h} px)")))?;
                let logf = opts.logf.clone();
                let log = move |m: &str| {
                    if let Some(f) = &logf {
                        f(m);
                    }
                };
                paint_page(&mut dev, page, Matrix::scale(scale, scale), Some(&log));
                Ok(dev.finish())
            }
        }
    }
}

/// Go `PDFOptions`.
///
/// Go also has `BundledFonts`; it has no effect on `WritePDF` (the layout
/// is made when the document opens), so it is an option of [`OpenOptions`]
/// only.
#[derive(Clone, Default)]
pub struct PdfOptions {
    /// The page size in points. When it is 0 or less, each page has the
    /// size of its layout page.
    pub page_width_pt: f64,
    /// When set, a taller layout page is cut into pages of this height.
    pub page_height_pt: f64,
    /// The content margin when the height is set: 36 (half an inch) if 0,
    /// none if negative.
    pub margin_pt: f64,
    /// The `/Title` of the document information.
    pub title: String,
    /// The threads that paint the pages; the number of processors if 0.
    pub workers: usize,
    pub logf: Option<Logf>,
    /// Read only by a conversion ([`crate::convert`]): the input is laid
    /// out for print media (`@media print`). [`Document::write_pdf`] does
    /// not read it (the layout is made when the document opens).
    pub print: bool,
}

impl Document {
    /// Go `WritePDF`: a reflow document (anything that the CSS engine laid
    /// out) as a PDF with selectable text. A PDF has no layout to write
    /// again, and gives [`ErrorKind::NoStructure`].
    pub fn write_pdf(&self, out: &mut dyn std::io::Write, opts: &PdfOptions) -> Result<(), Error> {
        self.write_pdf_with(out, opts, false)
    }

    /// `write_pdf`; with `band_all_items`, the test hook of
    /// `omnidoc_pdfwrite::Options`.
    pub(crate) fn write_pdf_with(
        &self,
        out: &mut dyn std::io::Write,
        opts: &PdfOptions,
        band_all_items: bool,
    ) -> Result<(), Error> {
        let Renderer::Reflow { pages, .. } = &self.renderer else {
            return Err(Error::new(
                ErrorKind::NoStructure,
                "omnidoc: WritePDF: document has no convertible structure",
            ));
        };
        let margin = match opts.margin_pt {
            m if m < 0.0 => 0.0,
            0.0 => 36.0,
            m => m,
        };
        omnidoc_pdfwrite::write_document(
            out,
            pages,
            &omnidoc_pdfwrite::Options {
                page_width_pt: opts.page_width_pt,
                page_height_pt: opts.page_height_pt,
                margin_pt: margin,
                title: opts.title.clone(),
                workers: opts.workers,
                logf: opts.logf.clone(),
                band_all_items,
            },
        )
        .map_err(|e| Error::other(format!("omnidoc: write pdf: {e}")))
    }
}

/// Go `SVGOptions`.
#[derive(Clone, Default)]
pub struct SvgOptions {
    /// User units for each point; 1 if it is 0 or less, or not finite. It
    /// sets the size of the document only.
    pub scale: f64,
    /// Fills the page before the content. `None` leaves it transparent. A
    /// background that the document propagates to the canvas takes
    /// precedence.
    pub background: Option<Rgba8>,
    /// The root `<title>`.
    pub title: String,
    /// The page that a conversion writes (an output holds one SVG
    /// document). [`Document::write_svg`] takes its page as a parameter.
    pub page: usize,
    pub logf: Option<Logf>,
    /// The fonts of the glyph outlines, as in [`RasterOptions`].
    pub font_provider: Option<Arc<dyn omnidoc_font::Provider>>,
    pub bundled_fonts: bool,
}

impl Document {
    /// Go `WriteSVG`: page `index` as an SVG document of paths, clips,
    /// masks and gradients, with glyphs as outlines.
    pub fn write_svg(
        &self,
        out: &mut dyn std::io::Write,
        index: usize,
        opts: &SvgOptions,
    ) -> Result<(), Error> {
        let (w_pt, h_pt) = self
            .renderer_page_size(index)
            .map_err(|e| e.context("omnidoc: write svg"))?;
        let scale = if opts.scale > 0.0 && opts.scale.is_finite() {
            opts.scale
        } else {
            1.0
        };
        let (fw, fh) = ((w_pt * scale).ceil(), (h_pt * scale).ceil());
        if !(fw >= 1.0 && fh >= 1.0 && fw <= f64::from(u32::MAX) && fh <= f64::from(u32::MAX)) {
            return Err(Error::other(format!(
                "omnidoc: write svg: degenerate page size {}x{}",
                format_g(fw),
                format_g(fh)
            )));
        }
        let logf = opts.logf.clone();
        let mut dev = omnidoc_svgwrite::SvgDevice::new(fw as u32, fh as u32, logf.clone());
        // One bad page must not stop a batch, and an SVG that stops part way
        // looks like a correct sparse page: report the fault as an error.
        let painted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.paint_vector(index, &mut dev, scale, opts)
        }));
        let fault = match painted {
            Ok(Ok(())) => None,
            Ok(Err(e)) => return Err(e.context(format!("omnidoc: write svg page {index}"))),
            Err(p) => Some(
                p.downcast_ref::<&str>()
                    .map(|s| (*s).to_string())
                    .or_else(|| p.downcast_ref::<String>().cloned())
                    .unwrap_or_default(),
            ),
        };
        if let Some(msg) = fault {
            if let Some(f) = &logf {
                f(&format!(
                    "svgwrite: recovered from panic painting page {index}: {msg}"
                ));
            }
            return Err(Error::other(format!(
                "omnidoc: write svg page {index}: panic painting page: {msg}"
            )));
        }
        let mut background = opts.background;
        if let Renderer::Reflow { pages, .. } = &self.renderer {
            if pages.canvas_background.a != 0 {
                background = Some(pages.canvas_background);
            }
        }
        let svg = dev.finish(&omnidoc_svgwrite::Options {
            background,
            title: opts.title.clone(),
        });
        out.write_all(svg.as_bytes())
            .map_err(|e| Error::other(format!("omnidoc: write svg: svgwrite: write: {e}")))
    }

    /// Go `paintVector`: the content of a page on any device.
    fn paint_vector(
        &self,
        index: usize,
        dev: &mut dyn omnidoc_render::Device,
        scale: f64,
        opts: &SvgOptions,
    ) -> Result<(), Error> {
        match &self.renderer {
            Renderer::Pdf { doc, .. } => {
                let page = pdf_page(doc, index)?;
                let raster = RasterOptions {
                    logf: opts.logf.clone(),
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
                        dpi: scale * 72.0,
                        background: None,
                        logf: opts.logf.clone(),
                        font_provider: raster.font_provider(),
                    },
                );
                Ok(())
            }
            Renderer::Reflow { pages, .. } => {
                let page = pages
                    .pages
                    .get(index)
                    .ok_or_else(|| page_out_of_range(index, pages.pages.len()))?;
                let logf = opts.logf.clone();
                let log = move |m: &str| {
                    if let Some(f) = &logf {
                        f(m);
                    }
                };
                paint_page(dev, page, Matrix::scale(scale, scale), Some(&log));
                Ok(())
            }
        }
    }
}

/// Go `reflowPagePixels`.
fn reflow_page_pixels(
    w_pt: f64,
    h_pt: f64,
    opts: &RasterOptions,
) -> Result<(u32, u32, f64), Error> {
    let scale = opts.dpi() / 72.0;
    let (fw, fh) = ((w_pt * scale).ceil(), (h_pt * scale).ceil());
    if !fw.is_finite() || !fh.is_finite() {
        return Err(Error::other(format!(
            "omnidoc: degenerate scaled page size {}x{}",
            format_g(fw),
            format_g(fh)
        )));
    }
    if fw * fh > MAX_RASTER_PIXELS {
        return Err(Error::other(format!(
            "omnidoc: page too large ({fw:.0}x{fh:.0} px exceeds {}-pixel cap; lower DPI)",
            MAX_RASTER_PIXELS as u64
        )));
    }
    // Go converts to int; a value of 0 or less (or NaN) is one pixel.
    let (w, h) = (fw as i64, fh as i64);
    if w <= 0 || h <= 0 {
        return Ok((1, 1, scale));
    }
    Ok((w as u32, h as u32, scale))
}

fn pdf_page(doc: &omnidoc_pdf::Document, index: usize) -> Result<&omnidoc_pdf::Page, Error> {
    doc.page(index).ok_or_else(|| {
        Error::other(format!(
            "page {index}: pdf: page index {index} out of range [0,{})",
            doc.page_count()
        ))
    })
}

/// The font provider when the caller gives none: the fonts in the
/// directory of the document, then (unless `bundled_fonts`) the fonts of
/// the operating system.
///
/// Go installs the directory provider in place of the operating system
/// fonts, so an HTML, Markdown or DOCX file never finds an installed font
/// (rule `os-fonts-with-dir` of `tests/document.rs`).
fn default_font_provider(opts: &OpenOptions) -> Option<Arc<dyn SystemFontProvider>> {
    let mut chain: Vec<Arc<dyn SystemFontProvider>> = Vec::new();
    if let Some(dir) = &opts.doc_font_dir {
        chain.push(Arc::new(DiskFontProvider { dir: dir.into() }));
    }
    if !opts.bundled_fonts {
        chain.push(Arc::new(match &opts.logf {
            Some(logf) => {
                let logf = logf.clone();
                OsFontProvider::with_logf(Box::new(move |m: &str| logf(m)))
            }
            None => OsFontProvider::new(),
        }));
    }
    match chain.len() {
        0 => None,
        1 => chain.pop(),
        _ => Some(Arc::new(ChainFontProvider(chain))),
    }
}

/// The loader and font provider of a directory, before the options of the
/// caller (Go `openReflowFrontend`, `OpenHTMLFile`).
fn with_dir(mut opts: OpenOptions, dir: &str) -> OpenOptions {
    if opts.loader.is_none() {
        opts.loader = Some(Arc::new(DirLoader { base: dir.into() }));
    }
    if opts.sys.is_none() {
        opts.doc_font_dir = Some(dir.into());
    }
    opts
}

/// Go `openDetected`.
pub(crate) fn open_detected(
    format: Format,
    data: Vec<u8>,
    dir: &str,
    opts: OpenOptions,
) -> Result<Document, Error> {
    match format {
        Format::Pdf => {
            let doc = omnidoc_pdf::Document::parse(data).map_err(|e| Error::other(e.to_string()))?;
            Ok(Document {
                renderer: Renderer::Pdf {
                    doc: Arc::new(doc),
                    logf: opts.logf.clone(),
                    root: std::sync::OnceLock::new(),
                },
                format: Format::Pdf,
            })
        }
        Format::Html => {
            let opts = if dir.is_empty() { opts } else { with_dir(opts, dir) };
            html_document(&data, opts)
        }
        Format::Markdown => {
            let opts = if dir.is_empty() { opts } else { with_dir(opts, dir) };
            let html = crate::markdown::to_html(&data).map_err(|e| {
                Error::new(
                    ErrorKind::TooDeeplyNested,
                    format!("omnidoc: document nesting too deep: {e}"),
                )
            })?;
            html_document(&html, opts).map(|d| d.with_format(format))
        }
        Format::Text => {
            let opts = if dir.is_empty() { opts } else { with_dir(opts, dir) };
            html_document(&frontends::text_to_html(&data), opts).map(|d| d.with_format(format))
        }
        Format::Csv | Format::Tsv => {
            let opts = if dir.is_empty() { opts } else { with_dir(opts, dir) };
            let comma = if format == Format::Csv { b',' } else { b'\t' };
            let rows = frontends::parse_separated_values(&data, comma);
            html_document(&frontends::rows_to_html(&rows), opts).map(|d| d.with_format(format))
        }
        Format::Xlsx | Format::Xls => {
            let opts = if dir.is_empty() { opts } else { with_dir(opts, dir) };
            let html = if format == Format::Xlsx {
                crate::xlsx::workbook_html(&data, &opts.sheets)?
            } else {
                crate::xlsx::xls_workbook_html(&data, &opts.sheets)?
            };
            html_document(&html, opts).map(|d| d.with_format(format))
        }
        Format::Rtf => {
            let logf = opts.logf.clone();
            let html = crate::rtf::to_html(&data, &mut |m| {
                if let Some(f) = &logf {
                    f(&m);
                }
            })
            .map_err(|e| Error::other(format!("omnidoc: {e}")))?;
            let opts = if dir.is_empty() { opts } else { with_dir(opts, dir) };
            html_document(&html, opts).map(|d| d.with_format(format))
        }
        Format::Docx => {
            let doc = omnidoc_docx::Document::open_bytes(&data).map_err(|e| {
                let kind = match e.kind {
                    omnidoc_docx::ErrorKind::TooDeeplyNested => ErrorKind::TooDeeplyNested,
                    _ => ErrorKind::Other,
                };
                Error::new(kind, e.to_string())
            })?;
            Ok(docx_document(&doc))
        }
        Format::Pptx => {
            let pres = crate::pptx::Presentation::open_bytes(&data)
                .map_err(|e| Error::other(format!("omnidoc: {e}")))?;
            let html = crate::pptx::presentation_to_html(&pres);
            // The slide size is the page size; a size of the caller wins.
            let opts = if dir.is_empty() { opts } else { with_dir(opts, dir) };
            let opts = opts.with_page_size_first(pres.slide_w_pt, pres.slide_h_pt);
            html_document(&html, opts).map(|d| d.with_format(format))
        }
        Format::Epub => {
            // The resources of a book are in its container, so the loader
            // of the directory is not used; a loader of the caller wins.
            let book = crate::epub::Book::open_bytes(&data)
                .map_err(|e| Error::other(format!("omnidoc: {e}")))?;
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
            let opts = opts.with_page_size_first(f64::from(w), f64::from(h));
            html_document(&html, opts).map(|d| d.with_format(format))
        }
        Format::Svg => Ok(Document {
            renderer: Renderer::Reflow {
                pages: frontends::svg_pages(&data, opts.logf.clone())?,
                root: None,
                loader: None,
            },
            format: Format::Svg,
        }),
        Format::Unknown => Err(Error::new(
            ErrorKind::UnknownFormat,
            "omnidoc: cannot detect the document format (open with an explicit format via OpenAs or OpenReaderAs, or use a recognizable file extension): unknown document format",
        )),
    }
}

/// Go `docxDocument`: the boxes of the document, laid out on the pages of
/// its section with the bundled fonts only.
fn docx_document(doc: &omnidoc_docx::Document) -> Document {
    let resolver = crate::docx::Resolver::new(doc);
    let root = crate::docx::lower(doc, &resolver);
    let running = crate::docx::lower_running(doc, &resolver);
    let loader = Arc::new(crate::docx::media_loader(doc));
    let s = &doc.section;
    let (w, h) = (s.page_w.points(), s.page_h.points());
    let cfg = PagedConfig {
        paged: true,
        fallback_w: w,
        fallback_h: h,
        explicit_size: false,
        pages: crate::docx::page_sheet(
            doc,
            running.contains_key(crate::docx::RUNNING_HEADER),
            running.contains_key(crate::docx::RUNNING_FOOTER),
        ),
        running: Some(&running),
    };
    // Go recovers a panic of the layout as one empty page.
    let laid = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        Engine::new(Arc::new(FaceCache::new()), Some(&*loader), None).layout_paged_doc(&root, &cfg)
    }));
    let pages = laid.unwrap_or_else(|_| Pages {
        pages: vec![omnidoc_layout::Page {
            width_pt: w,
            height_pt: h,
            items: Vec::new(),
        }],
        canvas_background: Rgba8::default(),
    });
    Document {
        renderer: Renderer::Reflow {
            pages,
            root: Some(Box::new(root)),
            loader: Some(loader),
        },
        format: Format::Docx,
    }
}

/// Go `htmlDocument`: parse, boxes, fonts, layout.
fn html_document(data: &[u8], opts: OpenOptions) -> Result<Document, Error> {
    let doc = omnidoc_html::Document::parse(data).map_err(|e| {
        let kind = match e {
            omnidoc_html::ParseError::TooDeeplyNested { .. } => ErrorKind::TooDeeplyNested,
            _ => ErrorKind::Other,
        };
        let text = match kind {
            ErrorKind::TooDeeplyNested => format!("document nesting too deep: {e}"),
            _ => e.to_string(),
        };
        Error::new(kind, format!("omnidoc: parse html: {text}"))
    })?;
    let loader = opts.loader.clone();
    let layout_logf: Option<omnidoc_layout_css::Logf> = opts.logf.clone();
    let mut tree = build(&doc, loader.as_deref(), opts.media, layout_logf.clone());
    let canvas = propagate_canvas_background(&mut tree.root);
    let sys = match &opts.sys {
        Some(s) => Some(s.clone()),
        None => default_font_provider(&opts),
    };
    let font_logf = opts
        .logf
        .clone()
        .map(|logf| Box::new(move |m: &str| logf(m)) as omnidoc_layout_font::Logf);
    let faces = Arc::new(FaceCache::with_fonts(
        &tree.faces,
        loader.clone(),
        sys,
        font_logf,
    ));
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
    };
    // Go recovers a panic of the layout as one empty page and logs it.
    let laid = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut engine = Engine::new(faces.clone(), loader.as_deref(), layout_logf.clone());
        engine.set_author_sheets(tree.author_sheets.clone());
        engine.layout_paged_doc(&tree.root, &cfg)
    }));
    let mut pages = laid.unwrap_or_else(|p| {
        if let Some(logf) = &opts.logf {
            let what = p
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            logf(&format!("css layout: recovered from panic: {what}"));
        }
        let h = if opts.paged { opts.page_height_pt } else { 0.0 };
        Pages {
            pages: vec![omnidoc_layout::Page {
                width_pt: opts.viewport_pt,
                height_pt: h,
                items: Vec::new(),
            }],
            canvas_background: Rgba8::default(),
        }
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
