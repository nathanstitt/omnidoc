//! Bitmap backend: [`RasterDevice`] implements the render `Device` on
//! `vello_cpu`, and [`render_page`] renders a PDF page with it.

mod device;
mod function;
mod image;
mod mesh;
mod page;
mod shading;
mod util;

pub use device::RasterDevice;
pub use image::JBIG2_DICTIONARY_BYTES;
pub use page::{render_page, run_page, Options, PageResources, RasterError};
pub use shading::{RampFn, Shading};
