//! An image converted to an image keeps its pixel size and its pixels. The
//! page of an image document maps 1:1 to the source pixels, so a default
//! raster (no `dpi`) must not rescale it to 150 dpi (a 2.083x upscale).
//! A non-image input keeps the 150 dpi default.

use omnidoc::{
    convert, encode_image, AlphaKind, ConvertOptions, Document, Format, ImageOptions, OpenOptions,
    Pixmap, RasterOptions, Rgba8,
};

const W: u32 = 37;
const H: u32 = 23;

/// Straight RGBA colour of the source pixel at `(x, y)`: every pixel differs,
/// so a shift, a blur or a rescale changes a value that the test compares.
fn source_px(x: u32, y: u32) -> [u8; 4] {
    [
        (x * 7 % 256) as u8,
        (y * 11 % 256) as u8,
        ((x + y) * 5 % 256) as u8,
        255,
    ]
}

fn source_pixmap() -> Pixmap {
    let mut data = Vec::new();
    for y in 0..H {
        for x in 0..W {
            data.extend_from_slice(&source_px(x, y));
        }
    }
    Pixmap {
        width: W,
        height: H,
        alpha: AlphaKind::Straight,
        data,
    }
}

fn encode(format: Format) -> Vec<u8> {
    let mut out = Vec::new();
    let opts = ImageOptions {
        format,
        quality: Some(100),
        ..Default::default()
    };
    encode_image(&mut out, &source_pixmap(), &opts).expect("the source encodes");
    out
}

fn to_image(input: &[u8], to: Format) -> Vec<u8> {
    let mut out = Vec::new();
    let opts = ConvertOptions {
        to,
        bundled_fonts: true,
        ..Default::default()
    };
    convert(input, &mut out, &opts).expect("the conversion works");
    out
}

/// The straight RGBA pixels of an encoded PNG, JPEG or WebP image.
fn decode(data: &[u8], format: Format) -> (u32, u32, Vec<u8>) {
    match format {
        Format::Png => {
            let mut r = png::Decoder::new(std::io::Cursor::new(data))
                .read_info()
                .expect("PNG header");
            let mut buf = vec![0; r.output_buffer_size().expect("PNG size")];
            let info = r.next_frame(&mut buf).expect("PNG frame");
            buf.truncate(info.buffer_size());
            let buf = match info.color_type {
                png::ColorType::Rgba => buf,
                png::ColorType::Rgb => buf
                    .chunks_exact(3)
                    .flat_map(|p| [p[0], p[1], p[2], 255])
                    .collect(),
                c => panic!("unexpected PNG colour type {c:?}"),
            };
            (info.width, info.height, buf)
        }
        Format::WebP => {
            let mut d = image_webp::WebPDecoder::new(std::io::Cursor::new(data)).expect("WebP");
            let (w, h) = d.dimensions();
            let mut buf = vec![0; d.output_buffer_size().expect("WebP size")];
            d.read_image(&mut buf).expect("WebP pixels");
            let buf = if d.has_alpha() {
                buf
            } else {
                buf.chunks_exact(3)
                    .flat_map(|p| [p[0], p[1], p[2], 255])
                    .collect()
            };
            (w, h, buf)
        }
        Format::Jpeg => {
            let img = image::load_from_memory_with_format(data, image::ImageFormat::Jpeg)
                .expect("JPEG")
                .to_rgba8();
            (img.width(), img.height(), img.into_raw())
        }
        f => panic!("not an image format: {f}"),
    }
}

/// Equal RGBA buffers; a failure names the first pixel that differs.
fn assert_same_pixels(got: &[u8], want: &[u8], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}: length");
    if let Some(i) = (0..got.len())
        .step_by(4)
        .find(|&i| got[i..i + 4] != want[i..i + 4])
    {
        let (x, y) = ((i / 4) as u32 % W, (i / 4) as u32 / W);
        panic!(
            "{what}: pixel ({x}, {y}) is {:?}, want {:?}",
            &got[i..i + 4],
            &want[i..i + 4]
        );
    }
}

/// A translucent source: `source_px` with a varying alpha.
fn translucent_png() -> Vec<u8> {
    let mut px = source_pixmap();
    for (i, p) in px.data.chunks_exact_mut(4).enumerate() {
        p[3] = 100 + (i % 150) as u8;
    }
    let mut out = Vec::new();
    encode_image(&mut out, &px, &ImageOptions::default()).expect("encodes");
    out
}

const IMAGE_FORMATS: [Format; 3] = [Format::Png, Format::Jpeg, Format::WebP];

#[test]
fn image_to_image_keeps_the_pixel_size() {
    for from in IMAGE_FORMATS {
        let input = encode(from);
        for to in IMAGE_FORMATS.into_iter().filter(|&t| t != from) {
            let (w, h, _) = decode(&to_image(&input, to), to);
            assert_eq!((w, h), (W, H), "{from} -> {to}");
        }
    }
}

#[test]
fn lossless_targets_keep_each_pixel() {
    for (from, to) in [
        (Format::WebP, Format::Png),
        (Format::Png, Format::WebP),
        (Format::Jpeg, Format::Png),
        (Format::Jpeg, Format::WebP),
    ] {
        let input = encode(from);
        // What the source decodes to: the reference for a lossy source.
        let (_, _, want) = decode(&input, from);
        let (_, _, got) = decode(&to_image(&input, to), to);
        assert_same_pixels(&got, &want, &format!("{from} -> {to}"));
    }
    // A known pixel of the lossless source keeps its colour.
    let (_, _, got) = decode(&to_image(&encode(Format::Png), Format::WebP), Format::WebP);
    let i = ((7 * W + 5) * 4) as usize;
    assert_eq!(got[i..i + 4], source_px(5, 7));
}

#[test]
fn page_size_of_an_image_is_its_pixel_size_in_points() {
    let doc = Document::open_bytes(encode(Format::Png), OpenOptions::new()).expect("opens");
    let (w, h) = doc.page_size(0).expect("page size");
    assert_eq!((w, h), (f64::from(W), f64::from(H)));
    // The page is one point to one source pixel, so 72 dpi is 1:1.
    let pix = doc
        .rasterize_page(0, &RasterOptions::default())
        .expect("rasterizes");
    assert_eq!((pix.width, pix.height), (W, H));
}

#[test]
fn explicit_dpi_wins_for_an_image() {
    let doc = Document::open_bytes(encode(Format::Png), OpenOptions::new()).expect("opens");
    let raster = |dpi| RasterOptions {
        dpi: Some(dpi),
        ..Default::default()
    };
    let pix = doc.rasterize_page(0, &raster(144.0)).expect("rasterizes");
    assert_eq!((pix.width, pix.height), (W * 2, H * 2));
    let pix = doc.rasterize_page(0, &raster(150.0)).expect("rasterizes");
    assert_eq!((pix.width, pix.height), (78, 48));
}

#[test]
fn non_image_input_keeps_150_dpi() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="48"><rect width="96" height="48" fill="#c81e3c"/></svg>"##;
    let png = to_image(svg, Format::Png);
    let (w, h, px) = decode(&png, Format::Png);
    // The SVG is 96 x 48 pt; 150 dpi gives 200 x 100 pixels.
    assert_eq!((w, h), (200, 100));
    let i = ((30 * w + 70) * 4) as usize;
    assert_eq!(px[i..i + 4], [0xc8, 0x1e, 0x3c, 255]);

    let html = b"<html><body style=\"margin:0\"><div style=\"width:96px;height:48px;background:#c81e3c\"></div></body></html>";
    let doc = Document::open_bytes(html.to_vec(), OpenOptions::new().bundled_fonts())
        .expect("the HTML opens");
    let (w_pt, _) = doc.page_size(0).expect("page size");
    let pix = doc
        .rasterize_page(0, &RasterOptions::default())
        .expect("rasterizes");
    assert_eq!(pix.width, (w_pt * 150.0 / 72.0).ceil() as u32);
}

/// The source pixels go to the encoder with no raster (a premultiplied
/// raster would round a translucent colour), so each pixel is exact.
#[test]
fn translucent_pixels_survive_a_lossless_target() {
    let input = translucent_png();
    let (_, _, want) = decode(&input, Format::Png);
    let (w, h, got) = decode(&to_image(&input, Format::WebP), Format::WebP);
    assert_eq!((w, h), (W, H));
    assert_same_pixels(&got, &want, "translucent png -> webp");
}

#[test]
fn translucent_webp_to_png_is_exact() {
    let webp = to_image(&translucent_png(), Format::WebP);
    let (_, _, want) = decode(&webp, Format::WebP);
    let (_, _, got) = decode(&to_image(&webp, Format::Png), Format::Png);
    assert_same_pixels(&got, &want, "translucent webp -> png");
}

/// The CLI gives US Letter as the page size for HTML; an image is one page of
/// its own size, so a page size of the caller does not apply to it.
#[test]
fn a_page_size_of_the_caller_does_not_resize_an_image() {
    let opts = OpenOptions::new().page_size(612.0, 792.0);
    let doc = Document::open_bytes(encode(Format::Png), opts).expect("opens");
    assert_eq!(
        doc.page_size(0).expect("page size"),
        (f64::from(W), f64::from(H))
    );
    assert_eq!(doc.page_count(), 1);
}

fn convert_with(input: &[u8], to: Format, image: ImageOptions) -> Vec<u8> {
    let mut out = Vec::new();
    let opts = ConvertOptions {
        to,
        bundled_fonts: true,
        image,
        ..Default::default()
    };
    convert(input, &mut out, &opts).expect("the conversion works");
    out
}

fn with_raster(raster: RasterOptions) -> ImageOptions {
    ImageOptions {
        raster,
        ..Default::default()
    }
}

#[test]
fn a_dpi_that_is_not_above_zero_is_unset_for_an_image() {
    let webp = to_image(&translucent_png(), Format::WebP);
    let (_, _, want) = decode(&webp, Format::WebP);
    for dpi in [0.0, -5.0, f64::NAN] {
        let raster = RasterOptions {
            dpi: Some(dpi),
            ..Default::default()
        };
        let png = convert_with(&webp, Format::Png, with_raster(raster.clone()));
        let (w, h, got) = decode(&png, Format::Png);
        assert_eq!((w, h), (W, H), "dpi {dpi}");
        assert_same_pixels(&got, &want, &format!("dpi {dpi}"));
        let doc = Document::open_bytes(webp.clone(), OpenOptions::new()).expect("opens");
        let pix = doc.rasterize_page(0, &raster).expect("rasterizes");
        assert_eq!((pix.width, pix.height), (W, H), "rasterize at dpi {dpi}");
    }
}

#[test]
fn an_opaque_source_keeps_the_white_page_at_a_set_dpi() {
    // 150 dpi: the page is 77.08 px wide, so the last column is partly
    // covered by the image; it is white behind it, not transparent.
    let png = convert_with(
        &encode(Format::WebP),
        Format::Png,
        with_raster(RasterOptions {
            dpi: Some(150.0),
            ..Default::default()
        }),
    );
    let (w, h, px) = decode(&png, Format::Png);
    assert_eq!((w, h), (78, 48));
    let i = (w as usize) * 4 - 1;
    assert_eq!(px[i], 255, "alpha of the last column");
}

#[test]
fn a_translucent_source_to_jpeg_is_flattened_on_white() {
    let src = translucent_png();
    let (_, _, want) = decode(&src, Format::Png);
    let (w, h, got) = decode(&to_image(&src, Format::Jpeg), Format::Jpeg);
    assert_eq!((w, h), (W, H));
    let i = ((11 * W + 10) * 4) as usize;
    let a = u32::from(want[i + 3]);
    for c in 0..3 {
        let over_white = (u32::from(want[i + c]) * a + 255 * (255 - a)) / 255;
        let diff = u32::from(got[i + c]).abs_diff(over_white);
        assert!(diff <= 16, "channel {c}: {} want {over_white}", got[i + c]);
    }
    assert_eq!(got[i + 3], 255);
}

#[test]
fn an_explicit_background_wins_for_an_image() {
    let raster = RasterOptions {
        background: Some(Rgba8::new(255, 0, 0, 255)),
        ..Default::default()
    };
    let webp = convert_with(&translucent_png(), Format::WebP, with_raster(raster));
    let (_, _, got) = decode(&webp, Format::WebP);
    // The source pixel (0, 0) is (0, 0, 0) at alpha 100, over red.
    let want = (255 * (255 - 100) / 255) as u8;
    assert!(got[0].abs_diff(want) <= 2, "red {} want {want}", got[0]);
    assert_eq!(got[3], 255);
}

#[test]
fn a_set_dpi_keeps_the_alpha_of_a_translucent_source() {
    let raster = RasterOptions {
        dpi: Some(144.0),
        ..Default::default()
    };
    let png = convert_with(
        &to_image(&translucent_png(), Format::WebP),
        Format::Png,
        with_raster(raster),
    );
    let (w, h, got) = decode(&png, Format::Png);
    assert_eq!((w, h), (W * 2, H * 2));
    assert!(got[3].abs_diff(100) <= 1, "alpha {}", got[3]);
}

#[test]
fn a_crop_applies_to_the_source_pixels() {
    let image = ImageOptions {
        crop: Some(omnidoc::crop::Options {
            width: 10,
            height: 10,
            ..Default::default()
        }),
        ..Default::default()
    };
    let webp = convert_with(&translucent_png(), Format::WebP, image);
    let (w, h, got) = decode(&webp, Format::WebP);
    assert_eq!((w, h), (10, 10));
    assert!(got.chunks_exact(4).all(|p| p[3] < 255), "alpha is kept");
}
