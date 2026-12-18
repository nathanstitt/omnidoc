//! An image in a header or a footer of a DOCX shows the media that the
//! relationships of its own part name (ECMA-376 Part 1, 11.3.9 and 11.3.6):
//! not the media that the same id names in the main part, and not nothing
//! when the main part does not have the id. The packages are made by the
//! writer of `omnidoc-docx`.

use omnidoc::{Document, Format, OpenOptions, RasterOptions};
use omnidoc_docx::{Block, Document as Docx, Drawing, HeaderFooter, ParaChild, Paragraph, Story};

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const GREEN: [u8; 3] = [0, 255, 0];

/// A 4x4 PNG of one opaque colour.
fn png(rgb: [u8; 3]) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = png::Encoder::new(&mut buf, 4, 4);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("PNG header");
    w.write_image_data(&rgb.repeat(16)).expect("PNG data");
    w.finish().expect("PNG end");
    buf
}

/// A paragraph with one inline image of 36 by 36 points.
fn image_paragraph(rel_id: String) -> Block {
    Block::Paragraph(Paragraph {
        content: vec![ParaChild::Drawing(Drawing {
            rel_id,
            width_emu: 457_200,
            height_emu: 457_200,
            ..Drawing::default()
        })],
        ..Paragraph::default()
    })
}

/// Adds a default header and footer, each with an image of its own part.
/// Returns the image ids of the header and the footer.
fn add_header_and_footer(doc: &mut Docx) -> (String, String) {
    doc.headers.insert("rIdHdr".into(), HeaderFooter::default());
    doc.footers.insert("rIdFtr".into(), HeaderFooter::default());
    let hid = doc
        .add_image_in(&Story::Header("rIdHdr".into()), "blue.png", png(BLUE))
        .expect("the header is there");
    let fid = doc
        .add_image_in(&Story::Footer("rIdFtr".into()), "green.png", png(GREEN))
        .expect("the footer is there");
    doc.headers.get_mut("rIdHdr").expect("header").blocks = vec![image_paragraph(hid.clone())];
    doc.footers.get_mut("rIdFtr").expect("footer").blocks = vec![image_paragraph(fid.clone())];
    doc.section.header_ref_default = "rIdHdr".into();
    doc.section.footer_ref_default = "rIdFtr".into();
    (hid, fid)
}

/// The pixels of the top and the bottom margin of page 0 at 72 dpi.
struct Bands {
    top: Vec<[u8; 3]>,
    bottom: Vec<[u8; 3]>,
}

fn render(doc: &Docx) -> Bands {
    let bytes = doc.to_bytes().expect("the writer writes the package");
    let doc = Document::open_bytes_as(Format::Docx, bytes, OpenOptions::new().bundled_fonts())
        .expect("the package opens");
    let opts = RasterOptions {
        dpi: Some(72.0),
        bundled_fonts: true,
        workers: std::num::NonZeroUsize::new(1),
        ..Default::default()
    };
    let pix = doc.rasterize_page(0, &opts).expect("the page renders");
    let (width, data) = (pix.width, &pix.data);
    let row = |y: u32| {
        (0..width).map(move |x| {
            let i = ((y * width + x) * 4) as usize;
            [data[i], data[i + 1], data[i + 2]]
        })
    };
    // The margins are 72 points (1 inch): the header and the footer are in
    // them, the body is not.
    Bands {
        top: (0..72).flat_map(row).collect(),
        bottom: (pix.height - 72..pix.height).flat_map(row).collect(),
    }
}

fn count(band: &[[u8; 3]], rgb: [u8; 3]) -> usize {
    band.iter()
        .filter(|p| p.iter().zip(rgb).all(|(a, b)| a.abs_diff(b) <= 8))
        .count()
}

#[test]
fn a_header_image_id_that_the_main_part_also_has_shows_the_header_image() {
    let mut doc = Docx::default();
    let body_id = doc.add_image("red.png", png(RED));
    doc.body.push(image_paragraph(body_id.clone()));
    let (hid, fid) = add_header_and_footer(&mut doc);
    // The writer gives each part its own ids, so the ids are the same.
    assert_eq!(hid, body_id);
    assert_eq!(fid, body_id);
    let bands = render(&doc);
    assert!(count(&bands.top, BLUE) > 900, "no header image");
    assert_eq!(count(&bands.top, RED), 0, "the header shows the body image");
    assert!(count(&bands.bottom, GREEN) > 900, "no footer image");
    assert_eq!(
        count(&bands.bottom, RED),
        0,
        "the footer shows the body image"
    );
}

#[test]
fn a_header_image_id_that_the_main_part_does_not_have_shows_the_header_image() {
    let mut doc = Docx::default();
    add_header_and_footer(&mut doc);
    let bands = render(&doc);
    assert!(count(&bands.top, BLUE) > 900, "no header image");
    assert!(count(&bands.bottom, GREEN) > 900, "no footer image");
}
