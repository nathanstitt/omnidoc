//! A PDF that the writer makes renders back with the colours and the alpha
//! of its images: the writer puts straight colours under the `/SMask`, and
//! the rasterizer reads them as straight (ISO 32000-1 11.6.5.3; rules
//! pdfwrite-smask-straight and raster-smask-straight).

use base64::Engine as _;
use omnidoc::{AlphaKind, Document, Format, OpenOptions, PdfOptions, RasterOptions, Rgba8};

/// A 4x4 PNG with each pixel `px` (straight RGBA).
fn png_data_url(px: [u8; 4]) -> String {
    let mut buf = Vec::new();
    let mut enc = png::Encoder::new(&mut buf, 4, 4);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("PNG header");
    w.write_image_data(&px.repeat(16)).expect("PNG data");
    w.finish().expect("PNG end");
    let b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
    format!("data:image/png;base64,{b64}")
}

/// The straight colour at the centre of the painted area of `pix`.
fn centre_pixel(pix: &omnidoc::Pixmap) -> [u8; 4] {
    let at = |x: u32, y: u32| {
        let i = ((y * pix.width + x) * 4) as usize;
        <[u8; 4]>::try_from(&pix.data[i..i + 4]).expect("a pixel")
    };
    let painted: Vec<(u32, u32)> = (0..pix.height)
        .flat_map(|y| (0..pix.width).map(move |x| (x, y)))
        .filter(|&(x, y)| at(x, y)[3] != 0)
        .collect();
    assert!(!painted.is_empty(), "nothing painted");
    let (x0, x1) = (
        painted.iter().map(|p| p.0).min().unwrap(),
        painted.iter().map(|p| p.0).max().unwrap(),
    );
    let (y0, y1) = (
        painted.iter().map(|p| p.1).min().unwrap(),
        painted.iter().map(|p| p.1).max().unwrap(),
    );
    let p = at((x0 + x1) / 2, (y0 + y1) / 2);
    match pix.alpha {
        AlphaKind::Straight => p,
        AlphaKind::Premultiplied => {
            let a = u32::from(p[3]);
            let c = |v: u8| ((u32::from(v) * 255 + a / 2) / a).min(255) as u8;
            [c(p[0]), c(p[1]), c(p[2]), p[3]]
        }
    }
}

#[test]
fn half_transparent_image_round_trips() {
    for want in [[0, 255, 0, 128], [40, 160, 80, 128], [200, 120, 30, 64]] {
        round_trip(want);
    }
}

fn round_trip(want: [u8; 4]) {
    let html = format!(
        "<img style=\"width:100px;height:100px\" src=\"{}\">",
        png_data_url(want)
    );
    let doc = Document::open_bytes_as(Format::Html, html.into_bytes(), OpenOptions::new())
        .expect("the HTML opens");
    let mut pdf = Vec::new();
    doc.write_pdf(&mut pdf, &PdfOptions::default())
        .expect("the PDF is written");

    let back = Document::open_bytes(pdf, OpenOptions::new()).expect("the PDF opens");
    let opts = RasterOptions {
        dpi: Some(72.0),
        background: Some(Rgba8::new(0, 0, 0, 0)),
        workers: std::num::NonZeroUsize::new(1),
        ..Default::default()
    };
    let got = centre_pixel(&back.rasterize_page(0, &opts).expect("the page renders"));
    for (g, w) in got.iter().zip(want) {
        assert!(g.abs_diff(w) <= 2, "got {got:?}, want {want:?}");
    }
}
