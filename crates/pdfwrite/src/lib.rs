//! The PDF backend: laid-out pages written as a PDF with selectable text.
//!
//! Each page is painted by the reflow painter into a [`Device`] that writes
//! content-stream operators. Glyphs are text in embedded fonts; paths,
//! clips, groups, masks and gradients stay vector. A shading with no native
//! form is sampled into an image, and a CSS or SVG filter paints
//! unfiltered (PDF has no filter operator).
//!
//! Rules of the output (each with its rule name):
//!
//! - An image has straight colours under its soft mask
//!   (pdf-image-straight).
//! - A sampled shading or mask image is upright (pdf-shading-flip).
//! - Text has the alpha and blend mode of its colour (pdf-text-alpha).
//! - The glyphs that follow one another with the same alpha and blend mode
//!   are one text object, and the glyphs of a baseline one `TJ` array whose
//!   adjustments put each glyph at its laid-out origin (pdf-text-runs).
//! - A cluster whose glyph codes do not give its characters through the
//!   ToUnicode CMap is marked content with an `/ActualText`
//!   (pdf-actual-text).
//! - The alpha of a gradient in a group applies (pdf-group-alpha-shading).
//! - An alpha mask reads the alpha of its content, not the luminosity
//!   (pdf-mask-alpha).
//! - An OpenType font with CFF outlines is a `/FontFile3 /OpenType`. A face
//!   with no outlines that a PDF can hold paints outlines (pdf-font-model).
//! - A clip to an empty path hides what follows (pdf-empty-clip).
//! - A layout page that is cut into bands is clipped to the content area
//!   of each band, and a band paints only the items that touch it, so the
//!   items next to a cut do not show again in the margins (pdf-band-clip).
//! - A form (a group, a mask) has the fonts in its resources, so text in a
//!   group has a font (pdf-form-fonts).
//! - A page with no content is written, so a blank document has pages
//!   (pdf-blank-page).
//! - The operators are balanced: a restore with no save does nothing, and
//!   an open save or group is closed at the end.
//!
//! [`Device`]: omnidoc_render::Device

mod device;
mod font;
mod object;
mod page;
mod shading;

pub use page::write_document;

/// Why a PDF could not be written.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The output did not take the data.
    #[error("write")]
    Write(#[source] std::io::Error),
    /// The writer allocated an object number and gave the object no value.
    /// A defect of the writer.
    #[error("object {0} allocated but never written")]
    Unfilled(usize),
}

/// The geometry of the PDF pages.
///
/// When the page size is not set (`None`, or a value that is not above 0),
/// each PDF page has the size of its layout page. When the height is set, a
/// taller layout page is cut into pages of that height, inset by
/// `margin_pt`.
#[derive(Clone, Default)]
pub struct Options {
    pub page_width_pt: Option<f64>,
    pub page_height_pt: Option<f64>,
    /// The inset of the content when the height is set; a negative value
    /// is 0.
    pub margin_pt: f64,
    /// The `/Title` of the document information.
    pub title: Option<String>,
    /// The threads that paint the pages; the number of processors if
    /// `None`.
    pub workers: Option<std::num::NonZeroUsize>,
}
