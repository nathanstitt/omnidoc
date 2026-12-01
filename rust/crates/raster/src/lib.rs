//! Bitmap backend: [`RasterDevice`] implements the render `Device` on
//! `vello_cpu`.
//!
//! Replaces the device half of Go `pkg/internal/raster` (`device.go`,
//! `stroke.go`, `blend.go`, `geom.go`). The PDF half (`page.go`, `image.go`,
//! `shading*.go`) is not ported yet: it needs the `pdf` and `content` crates.

mod device;
mod util;

pub use device::RasterDevice;
