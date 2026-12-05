//! The structure writers against Go: `TestRecordWriters`
//! (`pkg/omnidoc/portwrite_test.go`) opens each document with bundled fonts
//! and records the output and the log lines of each writer.

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use std::sync::atomic::{AtomicUsize, Ordering};

use omnidoc::{
    CsvOptions, Document, DocxOptions, EpubOptions, Format, HtmlWriteOptions, MarkdownOptions,
    OpenOptions, PptxOptions, RtfOptions, XlsxOptions,
};
use omnidoc_gostd::quote;
use sha2::{Digest, Sha256};

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn u32(&mut self) -> u32 {
        let (n, tail) = self.0.split_at(4);
        self.0 = tail;
        u32::from_le_bytes(n.try_into().unwrap())
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    fn text(&mut self) -> String {
        String::from_utf8(self.bytes().to_vec()).unwrap()
    }
}

type WriteFn = fn(&Document, &mut Vec<u8>, omnidoc::Logf) -> Result<(), omnidoc::Error>;

fn md(logf: omnidoc::Logf) -> MarkdownOptions {
    MarkdownOptions {
        logf: Some(logf),
        ..Default::default()
    }
}

/// The files of an image directory: name, size and the start of the
/// SHA-256.
fn image_files(dir: &std::path::Path) -> String {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    names.sort();
    let mut out = String::new();
    for n in names {
        let b = std::fs::read(dir.join(&n)).unwrap();
        let sum = Sha256::digest(&b);
        let hex: String = sum[..4].iter().map(|x| format!("{x:02x}")).collect();
        let _ = writeln!(out, "file {} {} {hex}", n.to_string_lossy(), b.len());
    }
    out
}

fn md_img(d: &Document, out: &mut Vec<u8>, logf: omnidoc::Logf) -> Result<(), omnidoc::Error> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "portimg-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let r = d.write_markdown(
        out,
        &MarkdownOptions {
            image_dir: dir.to_string_lossy().into_owned(),
            image_ref: "imgs/".into(),
            ..md(logf)
        },
    );
    out.extend_from_slice(image_files(&dir).as_bytes());
    let _ = std::fs::remove_dir_all(&dir);
    r
}

fn html(logf: omnidoc::Logf, fragment: bool) -> HtmlWriteOptions {
    HtmlWriteOptions {
        fragment,
        logf: Some(logf),
        ..Default::default()
    }
}

/// A fresh image directory.
fn image_dir() -> std::path::PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    std::env::temp_dir().join(format!(
        "portimg-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ))
}

fn html_img(d: &Document, out: &mut Vec<u8>, logf: omnidoc::Logf) -> Result<(), omnidoc::Error> {
    let dir = image_dir();
    let r = d.write_html(
        out,
        &HtmlWriteOptions {
            image_dir: dir.to_string_lossy().into_owned(),
            image_ref: "pics".into(),
            ..html(logf, true)
        },
    );
    out.extend_from_slice(image_files(&dir).as_bytes());
    let _ = std::fs::remove_dir_all(&dir);
    r
}

/// Go `portPict`: the data of each RTF picture as "png WxH HASH" of its
/// pixels (8-bit RGBA) or "jpeg HASH" of its bytes.
fn pict(rtf: &[u8]) -> Vec<u8> {
    let mut s = String::from_utf8_lossy(rtf).into_owned();
    let mut out = String::new();
    let hash = |b: &[u8]| -> String {
        Sha256::digest(b)[..4]
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect()
    };
    while let Some(i) = s.find("{\\pict") {
        let sp = i + s[i..].find(' ').unwrap();
        let end = sp + s[sp..].find('}').unwrap();
        out.push_str(&s[..=sp]);
        let hex = &s[sp + 1..end];
        let data: Option<Vec<u8>> = (0..hex.len())
            .step_by(2)
            .map(|k| {
                hex.get(k..k + 2)
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
            })
            .collect();
        match data {
            None => out.push_str("bad hex"),
            Some(data) if s[i..sp].contains("\\pngblip") => out.push_str(&png_pixels(&data, &hash)),
            Some(data) => out.push_str(&format!("jpeg {}", hash(&data))),
        }
        s = s[end..].to_string();
    }
    out.push_str(&s);
    out.into_bytes()
}

fn png_pixels(data: &[u8], hash: &dyn Fn(&[u8]) -> String) -> String {
    let mut d = png::Decoder::new(std::io::Cursor::new(data));
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let Ok(mut r) = d.read_info() else {
        return "bad png".into();
    };
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    let Ok(info) = r.next_frame(&mut buf) else {
        return "bad png".into();
    };
    buf.truncate(info.buffer_size());
    let pix: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Indexed => unreachable!(),
    };
    format!("png {}x{} {}", info.width, info.height, hash(&pix))
}

fn rtf(d: &Document, out: &mut Vec<u8>, opts: &RtfOptions) -> Result<(), omnidoc::Error> {
    let mut b = Vec::new();
    let r = d.write_rtf(&mut b, opts);
    out.extend_from_slice(&pict(&b));
    r
}

/// Go `portDocxOut`: the parts of a written package, the XML as text, a PNG
/// as its pixels, other media as length and hash.
fn docx_out(data: &[u8]) -> String {
    if data.is_empty() {
        return String::new();
    }
    let Ok(zip) = omnidoc_zip::Archive::new(data) else {
        return "bad zip".into();
    };
    let hash = |b: &[u8]| -> String {
        Sha256::digest(b)[..4]
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect()
    };
    let mut out = String::new();
    // The EPUB mimetype entry is first and stored.
    if data.get(30..38) == Some(b"mimetype") {
        let method = u16::from_le_bytes([data[8], data[9]]);
        let _ = writeln!(out, "first mimetype method {method}");
    }
    for f in &zip.files {
        let name = String::from_utf8_lossy(&f.name).into_owned();
        let Ok(body) = zip.read(f, 1 << 30) else {
            return "bad zip".into();
        };
        if name.ends_with(".xml")
            || name.ends_with(".rels")
            || name.ends_with(".xhtml")
            || name.ends_with(".opf")
            || name == "mimetype"
        {
            let _ = write!(out, "part {name}\n{}\n", String::from_utf8_lossy(&body));
        } else if name.ends_with(".png") {
            let _ = writeln!(out, "part {name} {}", png_pixels(&body, &hash));
        } else {
            let _ = writeln!(out, "part {name} {} {}", body.len(), hash(&body));
        }
    }
    out
}

fn docx(d: &Document, out: &mut Vec<u8>, opts: &DocxOptions) -> Result<(), omnidoc::Error> {
    let mut b = Vec::new();
    let r = d.write_docx(&mut b, opts);
    out.extend_from_slice(docx_out(&b).as_bytes());
    r
}

fn pptx(
    d: &Document,
    out: &mut Vec<u8>,
    w: f64,
    h: f64,
    logf: omnidoc::Logf,
) -> Result<(), omnidoc::Error> {
    let mut b = Vec::new();
    let opts = PptxOptions {
        slide_width_pt: w,
        slide_height_pt: h,
        logf: Some(logf),
    };
    let r = d.write_pptx(&mut b, &opts);
    out.extend_from_slice(docx_out(&b).as_bytes());
    r
}

fn epub(
    d: &Document,
    out: &mut Vec<u8>,
    title: &str,
    logf: omnidoc::Logf,
) -> Result<(), omnidoc::Error> {
    let mut b = Vec::new();
    let opts = EpubOptions {
        title: title.into(),
        logf: Some(logf),
    };
    let r = d.write_epub(&mut b, &opts);
    out.extend_from_slice(docx_out(&b).as_bytes());
    r
}

const WRITERS: [(&str, WriteFn); 22] = [
    ("csv", |d, out, logf| {
        d.write_csv(out, &CsvOptions { logf: Some(logf) })
    }),
    ("tsv", |d, out, logf| {
        d.write_tsv(out, &CsvOptions { logf: Some(logf) })
    }),
    ("md", |d, out, logf| d.write_markdown(out, &md(logf))),
    ("md60", |d, out, logf| {
        d.write_markdown(
            out,
            &MarkdownOptions {
                max_bytes: 60,
                ..md(logf)
            },
        )
    }),
    ("text", |d, out, logf| d.write_text(out, &md(logf))),
    ("html", |d, out, logf| d.write_html(out, &html(logf, false))),
    ("html-frag", |d, out, logf| {
        d.write_html(out, &html(logf, true))
    }),
    ("html-img", html_img),
    ("rtf", |d, out, logf| {
        rtf(
            d,
            out,
            &RtfOptions {
                logf: Some(logf),
                ..Default::default()
            },
        )
    }),
    ("rtf-page", |d, out, logf| {
        let opts = RtfOptions {
            page_width_pt: 300.03,
            page_height_pt: 500.0,
            margin_pt: -1.0,
            logf: Some(logf),
        };
        rtf(d, out, &opts)
    }),
    ("rtf-tiny", |d, out, logf| {
        let opts = RtfOptions {
            page_width_pt: 20.5,
            margin_pt: 10.03,
            logf: Some(logf),
            ..Default::default()
        };
        rtf(d, out, &opts)
    }),
    ("docx", |d, out, logf| {
        docx(
            d,
            out,
            &DocxOptions {
                logf: Some(logf),
                ..Default::default()
            },
        )
    }),
    ("docx-page", |d, out, logf| {
        let opts = DocxOptions {
            page_width_pt: 300.03,
            page_height_pt: 500.0,
            margin_pt: -1.0,
            logf: Some(logf),
        };
        docx(d, out, &opts)
    }),
    ("docx-tiny", |d, out, logf| {
        let opts = DocxOptions {
            page_width_pt: 20.5,
            page_height_pt: -3.0,
            margin_pt: 10.03,
            logf: Some(logf),
        };
        docx(d, out, &opts)
    }),
    ("xlsx", |d, out, logf| {
        let mut b = Vec::new();
        let r = d.write_xlsx(&mut b, &XlsxOptions { logf: Some(logf) });
        out.extend_from_slice(docx_out(&b).as_bytes());
        r
    }),
    ("pptx", |d, out, logf| pptx(d, out, 0.0, 0.0, logf)),
    ("pptx-size", |d, out, logf| pptx(d, out, 300.03, 60.5, logf)),
    ("pptx-half", |d, out, logf| pptx(d, out, 0.0, 300.0, logf)),
    ("pptx-flat", |d, out, logf| pptx(d, out, 300.0, 0.0, logf)),
    ("epub", |d, out, logf| epub(d, out, "", logf)),
    ("epub-title", |d, out, logf| {
        epub(d, out, r#"T & "x" <y>"#, logf)
    }),
    ("md-img", md_img),
];
fn transcript(name: &str, format: Format, data: &[u8], sheets: &[String]) -> String {
    let mut tr = String::new();
    let mut opts = OpenOptions::new()
        .bundled_fonts()
        .logf(Arc::new(|_: &str| {}))
        .sheets(sheets.iter().cloned());
    // A case "dir/PATH" is opened with the loader of its directory in
    // testdata.
    if let Some(path) = name.strip_prefix("dir/") {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../testdata")
            .join(path)
            .parent()
            .unwrap()
            .to_path_buf();
        opts = opts.resource_loader(Arc::new(omnidoc_resource::DirLoader { base: dir }));
    }
    let doc = match Document::open_bytes_as(format, data.to_vec(), opts) {
        Ok(d) => d,
        Err(e) => {
            let _ = writeln!(tr, "open: {e}");
            return tr;
        }
    };
    for (name, write) in WRITERS {
        let logs = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = logs.clone();
        let mut out = Vec::new();
        let r = write(
            &doc,
            &mut out,
            Arc::new(move |m: &str| sink.lock().unwrap().push(m.to_string())),
        );
        let _ = writeln!(tr, "{name} {}", quote(&String::from_utf8_lossy(&out)));
        for l in logs.lock().unwrap().iter() {
            let _ = writeln!(tr, "{name} log {}", quote(l));
        }
        if let Err(e) = r {
            let _ = writeln!(tr, "{name} error {}", quote(&e.to_string()));
        }
    }
    tr
}

/// The cases that Go does not run, with the Rust transcript.
fn fixed(name: &str) -> Option<&'static str> {
    match name {
        // The cell of 1000 x 65534 slots is over the grid budget and is
        // dropped; Go takes more than 4 GB.
        "fixed/huge-span" => Some(
            r#"csv "\ny\n"
tsv "\ny\n"
md "|  |\n| --- |\n| y |\n"
md log "markdown table: no header row; promoting first row to GFM header"
md60 "|  |\n| --- |\n| y |\n"
md60 log "markdown table: no header row; promoting first row to GFM header"
text " \ny\n"
html "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body>\n<table>\n  <tbody>\n    <tr>\n      <td colspan=\"1000\" rowspan=\"65534\">x</td>\n    </tr>\n    <tr>\n      <td>y</td>\n    </tr>\n  </tbody>\n</table>\n</body>\n</html>\n"
html-frag "<table>\n  <tbody>\n    <tr>\n      <td colspan=\"1000\" rowspan=\"65534\">x</td>\n    </tr>\n    <tr>\n      <td>y</td>\n    </tr>\n  </tbody>\n</table>\n"
html-img "<table>\n  <tbody>\n    <tr>\n      <td colspan=\"1000\" rowspan=\"65534\">x</td>\n    </tr>\n    <tr>\n      <td>y</td>\n    </tr>\n  </tbody>\n</table>\n"
rtf "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw12240\\paperh15840\\margl1440\\margr1440\\margt1440\\margb1440\n\\trowd\\trgaph108\\cellx9360\n{\\intbl\\cell}\\row\n\\trowd\\trgaph108\\cellx9360\n{\\intbl y\\cell}\\row\n}\n"
rtf-page "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw6001\\paperh10000\\margl0\\margr0\\margt0\\margb0\n\\trowd\\trgaph108\\cellx6001\n{\\intbl\\cell}\\row\n\\trowd\\trgaph108\\cellx6001\n{\\intbl y\\cell}\\row\n}\n"
rtf-tiny "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw12240\\paperh15840\\margl201\\margr201\\margt201\\margb201\n\\trowd\\trgaph108\\cellx20\n{\\intbl\\cell}\\row\n\\trowd\\trgaph108\\cellx20\n{\\intbl y\\cell}\\row\n}\n"
docx body <w:body><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"9360\"/></w:tblGrid><w:tr><w:tc><w:p/></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>y</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx-page body <w:body><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"6001\"/></w:tblGrid><w:tr><w:tc><w:p/></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>y</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w=\"6001\" w:h=\"10000\"/><w:pgMar w:top=\"0\" w:right=\"0\" w:bottom=\"0\" w:left=\"0\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx-tiny body <w:body><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"20\"/></w:tblGrid><w:tr><w:tc><w:p/></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>y</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w=\"410\" w:h=\"15840\"/><w:pgMar w:top=\"201\" w:right=\"201\" w:bottom=\"201\" w:left=\"201\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
xlsx <sheets><sheet name=\"Table 1\" sheetId=\"1\" r:id=\"rId1\"/></sheets>
xlsx <sheetData><row r=\"1\"></row><row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><t xml:space=\"preserve\">y</t></is></c></row></sheetData>
pptx <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"2\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"711200\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>y</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>
pptx-size <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"2\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"190519\" y=\"38418\"/><a:ext cx=\"3429343\" cy=\"711200\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"3429343\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>y</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>
pptx-size log "pptxwrite: slide content overflows its frame (clipped visually; content preserved)"
pptx-half <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"2\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"711200\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>y</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>
pptx-flat <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"2\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"711200\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>y</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>
epub <ol>\n<li><a href=\"chap1.xhtml\">Chapter 1</a></li>\n</ol>
epub <body>\n<table>\n  <tbody>\n    <tr>\n      <td colspan=\"1000\" rowspan=\"65534\">x</td>\n    </tr>\n    <tr>\n      <td>y</td>\n    </tr>\n  </tbody>\n</table>\n</body>
epub-title <ol>\n<li><a href=\"chap1.xhtml\">Chapter 1</a></li>\n</ol>
epub-title <body>\n<table>\n  <tbody>\n    <tr>\n      <td colspan=\"1000\" rowspan=\"65534\">x</td>\n    </tr>\n    <tr>\n      <td>y</td>\n    </tr>\n  </tbody>\n</table>\n</body>
md-img "|  |\n| --- |\n| y |\n"
md-img log "markdown table: no header row; promoting first row to GFM header"
"#,
        ),
        // Plain text has plain table cells and the alt text with no
        // Markdown escapes; Go writes Markdown there.
        "fixed/plain-text" => Some(
            r#"csv "H_1,wide header\na|b c,\n"
csv log "csvwrite: dropped 1 non-table block(s); CSV carries tables only"
tsv "H_1\twide header\na|b c\t\n"
tsv log "csvwrite: dropped 1 non-table block(s); CSV carries tables only"
md "**Cap **b****\n\n| H\\_1 | wide header |\n| --- | --- |\n| **a**\\|b <br> c |  |\n\n![a\\_b \\[c\\]](data:,x)\n"
md60 "**Cap **b****\n\n| H\\_1 | wide header |\n| --- | --- |\n| **a**\\"
text "Cap b\n\nH_1    wide header\na|b c\n\na_b [c]\n"
html "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body>\n<table>\n  <caption>Cap <strong>b</strong></caption>\n  <thead>\n    <tr>\n      <th>H_1</th>\n      <th>wide header</th>\n    </tr>\n  </thead>\n  <tbody>\n    <tr>\n      <td><strong>a</strong>|b<br>c</td>\n    </tr>\n  </tbody>\n</table>\n<p><img src=\"data:,x\" alt=\"a_b [c]\"></p>\n</body>\n</html>\n"
html-frag "<table>\n  <caption>Cap <strong>b</strong></caption>\n  <thead>\n    <tr>\n      <th>H_1</th>\n      <th>wide header</th>\n    </tr>\n  </thead>\n  <tbody>\n    <tr>\n      <td><strong>a</strong>|b<br>c</td>\n    </tr>\n  </tbody>\n</table>\n<p><img src=\"data:,x\" alt=\"a_b [c]\"></p>\n"
html-img "<table>\n  <caption>Cap <strong>b</strong></caption>\n  <thead>\n    <tr>\n      <th>H_1</th>\n      <th>wide header</th>\n    </tr>\n  </thead>\n  <tbody>\n    <tr>\n      <td><strong>a</strong>|b<br>c</td>\n    </tr>\n  </tbody>\n</table>\n<p><img src=\"pics/2d711642b726.img\" alt=\"a_b [c]\"></p>\nfile 2d711642b726.img 1 2d711642\n"
rtf "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw12240\\paperh15840\\margl1440\\margr1440\\margt1440\\margb1440\n{\\pard {\\b Cap }{\\b b}\\par}\n\\trowd\\trgaph108\\trhdr\\cellx4680\\cellx9360\n{\\intbl {\\b H_1}\\cell}{\\intbl {\\b wide header}\\cell}\\row\n\\trowd\\trgaph108\\cellx4680\\cellx9360\n{\\intbl {\\b a}|b\\line c\\cell}{\\intbl\\cell}\\row\n{\\pard a_b [c]\\par}\n}\n"
rtf log "rtfwrite: decoding image \"data:,x\": image: unknown format; keeping alt text"
rtf-page "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw6001\\paperh10000\\margl0\\margr0\\margt0\\margb0\n{\\pard {\\b Cap }{\\b b}\\par}\n\\trowd\\trgaph108\\trhdr\\cellx3000\\cellx6000\n{\\intbl {\\b H_1}\\cell}{\\intbl {\\b wide header}\\cell}\\row\n\\trowd\\trgaph108\\cellx3000\\cellx6000\n{\\intbl {\\b a}|b\\line c\\cell}{\\intbl\\cell}\\row\n{\\pard a_b [c]\\par}\n}\n"
rtf-page log "rtfwrite: decoding image \"data:,x\": image: unknown format; keeping alt text"
rtf-tiny "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw12240\\paperh15840\\margl201\\margr201\\margt201\\margb201\n{\\pard {\\b Cap }{\\b b}\\par}\n\\trowd\\trgaph108\\trhdr\\cellx10\\cellx20\n{\\intbl {\\b H_1}\\cell}{\\intbl {\\b wide header}\\cell}\\row\n\\trowd\\trgaph108\\cellx10\\cellx20\n{\\intbl {\\b a}|b\\line c\\cell}{\\intbl\\cell}\\row\n{\\pard a_b [c]\\par}\n}\n"
rtf-tiny log "rtfwrite: decoding image \"data:,x\": image: unknown format; keeping alt text"
docx body <w:body><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t xml:space=\"preserve\">Cap </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>b</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"4680\"/><w:gridCol w:w=\"4680\"/></w:tblGrid><w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>H_1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>wide header</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>a</w:t></w:r><w:r><w:t>|b</w:t></w:r></w:p><w:p><w:r><w:t>c</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p><w:r><w:t>a_b [c]</w:t></w:r></w:p><w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx log "docxwrite: decoding image \"data:,x\": image: unknown format; keeping alt text"
docx-page body <w:body><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t xml:space=\"preserve\">Cap </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>b</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"3000\"/><w:gridCol w:w=\"3000\"/></w:tblGrid><w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>H_1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>wide header</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>a</w:t></w:r><w:r><w:t>|b</w:t></w:r></w:p><w:p><w:r><w:t>c</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p><w:r><w:t>a_b [c]</w:t></w:r></w:p><w:sectPr><w:pgSz w:w=\"6001\" w:h=\"10000\"/><w:pgMar w:top=\"0\" w:right=\"0\" w:bottom=\"0\" w:left=\"0\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx-page log "docxwrite: decoding image \"data:,x\": image: unknown format; keeping alt text"
docx-tiny body <w:body><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t xml:space=\"preserve\">Cap </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>b</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"10\"/><w:gridCol w:w=\"10\"/></w:tblGrid><w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>H_1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>wide header</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>a</w:t></w:r><w:r><w:t>|b</w:t></w:r></w:p><w:p><w:r><w:t>c</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p><w:r><w:t>a_b [c]</w:t></w:r></w:p><w:sectPr><w:pgSz w:w=\"410\" w:h=\"15840\"/><w:pgMar w:top=\"201\" w:right=\"201\" w:bottom=\"201\" w:left=\"201\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx-tiny log "docxwrite: decoding image \"data:,x\": image: unknown format; keeping alt text"
xlsx <sheets><sheet name=\"Cap b\" sheetId=\"1\" r:id=\"rId1\"/></sheets>
xlsx <sheetData><row r=\"1\"><c r=\"A1\" s=\"1\" t=\"inlineStr\"><is><t xml:space=\"preserve\">H_1</t></is></c><c r=\"B1\" s=\"1\" t=\"inlineStr\"><is><t xml:space=\"preserve\">wide header</t></is></c></row><row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><t xml:space=\"preserve\">a|b c</t></is></c></row></sheetData>
xlsx log "xlsxwrite: dropped 1 non-table block(s); XLSX carries tables only"
pptx <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>Cap </a:t></a:r><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>b</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"3\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"819150\"/><a:ext cx=\"10972800\" cy=\"711200\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"5486400\"/><a:gridCol w=\"5486400\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>H_1</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>wide header</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>a</a:t></a:r><a:r><a:rPr lang=\"en-US\"/><a:t>|b</a:t></a:r></a:p><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>c</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"4\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"1701800\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>a_b [c]</a:t></a:r></a:p></p:txBody></p:sp></p:spTree>
pptx log "pptxwrite: decoding image \"data:,x\": image: unknown format; keeping alt text"
pptx-size <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"190519\" y=\"38418\"/><a:ext cx=\"3429343\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>Cap </a:t></a:r><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>b</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"3\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"190519\" y=\"362426\"/><a:ext cx=\"3429343\" cy=\"711200\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"1714671\"/><a:gridCol w=\"1714671\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>H_1</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>wide header</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>a</a:t></a:r><a:r><a:rPr lang=\"en-US\"/><a:t>|b</a:t></a:r></a:p><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>c</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"4\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"190519\" y=\"1092835\"/><a:ext cx=\"3429343\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>a_b [c]</a:t></a:r></a:p></p:txBody></p:sp></p:spTree>
pptx-size log "pptxwrite: decoding image \"data:,x\": image: unknown format; keeping alt text"
pptx-size log "pptxwrite: slide content overflows its frame (clipped visually; content preserved)"
pptx-half <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>Cap </a:t></a:r><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>b</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"3\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"819150\"/><a:ext cx=\"10972800\" cy=\"711200\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"5486400\"/><a:gridCol w=\"5486400\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>H_1</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>wide header</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>a</a:t></a:r><a:r><a:rPr lang=\"en-US\"/><a:t>|b</a:t></a:r></a:p><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>c</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"4\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"1701800\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>a_b [c]</a:t></a:r></a:p></p:txBody></p:sp></p:spTree>
pptx-half log "pptxwrite: decoding image \"data:,x\": image: unknown format; keeping alt text"
pptx-flat <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>Cap </a:t></a:r><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>b</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"3\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"819150\"/><a:ext cx=\"10972800\" cy=\"711200\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"5486400\"/><a:gridCol w=\"5486400\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>H_1</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>wide header</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>a</a:t></a:r><a:r><a:rPr lang=\"en-US\"/><a:t>|b</a:t></a:r></a:p><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>c</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"4\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"1701800\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>a_b [c]</a:t></a:r></a:p></p:txBody></p:sp></p:spTree>
pptx-flat log "pptxwrite: decoding image \"data:,x\": image: unknown format; keeping alt text"
epub <ol>\n<li><a href=\"chap1.xhtml\">Chapter 1</a></li>\n</ol>
epub <body>\n<table>\n  <caption>Cap <strong>b</strong></caption>\n  <thead>\n    <tr>\n      <th>H_1</th>\n      <th>wide header</th>\n    </tr>\n  </thead>\n  <tbody>\n    <tr>\n      <td><strong>a</strong>|b<br/>c</td>\n    </tr>\n  </tbody>\n</table>\n<p><img src=\"data:,x\" alt=\"a_b [c]\"/></p>\n</body>
epub-title <ol>\n<li><a href=\"chap1.xhtml\">Chapter 1</a></li>\n</ol>
epub-title <body>\n<table>\n  <caption>Cap <strong>b</strong></caption>\n  <thead>\n    <tr>\n      <th>H_1</th>\n      <th>wide header</th>\n    </tr>\n  </thead>\n  <tbody>\n    <tr>\n      <td><strong>a</strong>|b<br/>c</td>\n    </tr>\n  </tbody>\n</table>\n<p><img src=\"data:,x\" alt=\"a_b [c]\"/></p>\n</body>
md-img "**Cap **b****\n\n| H\\_1 | wide header |\n| --- | --- |\n| **a**\\|b <br> c |  |\n\n![a\\_b \\[c\\]](imgs/2d711642b726.img)\nfile 2d711642b726.img 1 2d711642\n"
"#,
        ),
        // The data: image of a table cell goes to a file with
        // `image_dir`; Go keeps it inline.
        // The extent of an image saturates; Go wraps it to a negative
        // number.
        "fixed/huge-image-size" => Some(
            r#"csv ""
csv log "csvwrite: document has no tables; output is empty"
tsv ""
tsv log "csvwrite: document has no tables; output is empty"
md "![w](data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==)\n"
md60 "![w](data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABC"
text "w\n"
html "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body>\n<p><img src=\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==\" alt=\"w\"></p>\n</body>\n</html>\n"
html-frag "<p><img src=\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==\" alt=\"w\"></p>\n"
html-img "<p><img src=\"pics/6b7fa434f92a.png\" alt=\"w\"></p>\nfile 6b7fa434f92a.png 70 6b7fa434\n"
rtf "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw12240\\paperh15840\\margl1440\\margr1440\\margt1440\\margb1440\n{\\pard {\\pict\\pngblip\\picwgoal15000000000000000\\pichgoal9223372036854775807 png 1x1 185768be}\\par}\n}\n"
rtf-page "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw6001\\paperh10000\\margl0\\margr0\\margt0\\margb0\n{\\pard {\\pict\\pngblip\\picwgoal15000000000000000\\pichgoal9223372036854775807 png 1x1 185768be}\\par}\n}\n"
rtf-tiny "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw12240\\paperh15840\\margl201\\margr201\\margt201\\margb201\n{\\pard {\\pict\\pngblip\\picwgoal15000000000000000\\pichgoal9223372036854775807 png 1x1 185768be}\\par}\n}\n"
docx body <w:body><w:p><w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"><wp:extent cx=\"9223372036854775807\" cy=\"9223372036854775807\"/><wp:docPr id=\"1\" name=\"Picture 1\" descr=\"w\"/><a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:nvPicPr><pic:cNvPr id=\"1\" name=\"Picture 1\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rId1\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"9223372036854775807\" cy=\"9223372036854775807\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p><w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx part word/media/image1.png png 1x1 185768be
docx-page body <w:body><w:p><w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"><wp:extent cx=\"9223372036854775807\" cy=\"9223372036854775807\"/><wp:docPr id=\"1\" name=\"Picture 1\" descr=\"w\"/><a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:nvPicPr><pic:cNvPr id=\"1\" name=\"Picture 1\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rId1\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"9223372036854775807\" cy=\"9223372036854775807\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p><w:sectPr><w:pgSz w:w=\"6001\" w:h=\"10000\"/><w:pgMar w:top=\"0\" w:right=\"0\" w:bottom=\"0\" w:left=\"0\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx-page part word/media/image1.png png 1x1 185768be
docx-tiny body <w:body><w:p><w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"><wp:extent cx=\"9223372036854775807\" cy=\"9223372036854775807\"/><wp:docPr id=\"1\" name=\"Picture 1\" descr=\"w\"/><a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:nvPicPr><pic:cNvPr id=\"1\" name=\"Picture 1\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rId1\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"9223372036854775807\" cy=\"9223372036854775807\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p><w:sectPr><w:pgSz w:w=\"410\" w:h=\"15840\"/><w:pgMar w:top=\"201\" w:right=\"201\" w:bottom=\"201\" w:left=\"201\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx-tiny part word/media/image1.png png 1x1 185768be
xlsx <sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets>
xlsx <sheetData/>
xlsx log "xlsxwrite: document has no tables; writing a workbook with one empty sheet"
pptx <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:pic><p:nvPicPr><p:cNvPr id=\"2\" name=\"Picture\" descr=\"w\"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rId100\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"101206216686\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree>
pptx part ppt/media/image1.png png 1x1 185768be
pptx log "pptxwrite: slide content overflows its frame (clipped visually; content preserved)"
pptx-size <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:pic><p:nvPicPr><p:cNvPr id=\"2\" name=\"Picture\" descr=\"w\"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rId100\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x=\"190519\" y=\"38418\"/><a:ext cx=\"3429343\" cy=\"31630105409\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree>
pptx-size part ppt/media/image1.png png 1x1 185768be
pptx-size log "pptxwrite: slide content overflows its frame (clipped visually; content preserved)"
pptx-half <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:pic><p:nvPicPr><p:cNvPr id=\"2\" name=\"Picture\" descr=\"w\"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rId100\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"101206216686\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree>
pptx-half part ppt/media/image1.png png 1x1 185768be
pptx-half log "pptxwrite: slide content overflows its frame (clipped visually; content preserved)"
pptx-flat <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:pic><p:nvPicPr><p:cNvPr id=\"2\" name=\"Picture\" descr=\"w\"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rId100\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"101206216686\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree>
pptx-flat part ppt/media/image1.png png 1x1 185768be
pptx-flat log "pptxwrite: slide content overflows its frame (clipped visually; content preserved)"
epub <ol>\n<li><a href=\"chap1.xhtml\">Chapter 1</a></li>\n</ol>
epub <body>\n<p><img src=\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==\" alt=\"w\"/></p>\n</body>
epub-title <ol>\n<li><a href=\"chap1.xhtml\">Chapter 1</a></li>\n</ol>
epub-title <body>\n<p><img src=\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==\" alt=\"w\"/></p>\n</body>
md-img "![w](imgs/6b7fa434f92a.png)\nfile 6b7fa434f92a.png 70 6b7fa434\n"
"#,
        ),
        // A sheet name is cut at 31 UTF-16 units, not at a byte, and has
        // no apostrophe or control character; Go cuts at a byte and keeps
        // them, and Excel does not open the workbook.
        "fixed/xlsx-sheet-names" => Some(
            r#"csv "1\n\n2\n\n3\n\n4\n\n5\n"
tsv "1\n\n2\n\n3\n\n4\n\n5\n"
md "**abcdefghijklmnopqrstuvwxyzabcdé**\n\n| 1 |\n| --- |\n\n**abcdefghijklmnopqrstuvwxyzabcdé**\n\n| 2 |\n| --- |\n\n**'quoted'**\n\n| 3 |\n| --- |\n\n**c\x01t**\n\n| 4 |\n| --- |\n\n**\x01**\n\n| 5 |\n| --- |\n"
md log "markdown table: no header row; promoting first row to GFM header"
md log "markdown table: no header row; promoting first row to GFM header"
md log "markdown table: no header row; promoting first row to GFM header"
md log "markdown table: no header row; promoting first row to GFM header"
md log "markdown table: no header row; promoting first row to GFM header"
md60 "**abcdefghijklmnopqrstuvwxyzabcdé**\n\n| 1 |\n| --- |\n\n**abcde"
md60 log "markdown table: no header row; promoting first row to GFM header"
md60 log "markdown table: no header row; promoting first row to GFM header"
md60 log "markdown table: no header row; promoting first row to GFM header"
md60 log "markdown table: no header row; promoting first row to GFM header"
md60 log "markdown table: no header row; promoting first row to GFM header"
text "abcdefghijklmnopqrstuvwxyzabcdé\n\n1\n\nabcdefghijklmnopqrstuvwxyzabcdé\n\n2\n\n'quoted'\n\n3\n\nc\x01t\n\n4\n\n\x01\n\n5\n"
html "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body>\n<table>\n  <caption>abcdefghijklmnopqrstuvwxyzabcdé</caption>\n  <tbody>\n    <tr>\n      <td>1</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>abcdefghijklmnopqrstuvwxyzabcdé</caption>\n  <tbody>\n    <tr>\n      <td>2</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>'quoted'</caption>\n  <tbody>\n    <tr>\n      <td>3</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>c\x01t</caption>\n  <tbody>\n    <tr>\n      <td>4</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>\x01</caption>\n  <tbody>\n    <tr>\n      <td>5</td>\n    </tr>\n  </tbody>\n</table>\n</body>\n</html>\n"
html-frag "<table>\n  <caption>abcdefghijklmnopqrstuvwxyzabcdé</caption>\n  <tbody>\n    <tr>\n      <td>1</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>abcdefghijklmnopqrstuvwxyzabcdé</caption>\n  <tbody>\n    <tr>\n      <td>2</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>'quoted'</caption>\n  <tbody>\n    <tr>\n      <td>3</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>c\x01t</caption>\n  <tbody>\n    <tr>\n      <td>4</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>\x01</caption>\n  <tbody>\n    <tr>\n      <td>5</td>\n    </tr>\n  </tbody>\n</table>\n"
html-img "<table>\n  <caption>abcdefghijklmnopqrstuvwxyzabcdé</caption>\n  <tbody>\n    <tr>\n      <td>1</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>abcdefghijklmnopqrstuvwxyzabcdé</caption>\n  <tbody>\n    <tr>\n      <td>2</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>'quoted'</caption>\n  <tbody>\n    <tr>\n      <td>3</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>c\x01t</caption>\n  <tbody>\n    <tr>\n      <td>4</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>\x01</caption>\n  <tbody>\n    <tr>\n      <td>5</td>\n    </tr>\n  </tbody>\n</table>\n"
rtf "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw12240\\paperh15840\\margl1440\\margr1440\\margt1440\\margb1440\n{\\pard {\\b abcdefghijklmnopqrstuvwxyzabcd\\u233?}\\par}\n\\trowd\\trgaph108\\cellx9360\n{\\intbl 1\\cell}\\row\n{\\pard {\\b abcdefghijklmnopqrstuvwxyzabcd\\u233?}\\par}\n\\trowd\\trgaph108\\cellx9360\n{\\intbl 2\\cell}\\row\n{\\pard {\\b 'quoted'}\\par}\n\\trowd\\trgaph108\\cellx9360\n{\\intbl 3\\cell}\\row\n{\\pard {\\b c\x01t}\\par}\n\\trowd\\trgaph108\\cellx9360\n{\\intbl 4\\cell}\\row\n{\\pard {\\b \x01}\\par}\n\\trowd\\trgaph108\\cellx9360\n{\\intbl 5\\cell}\\row\n}\n"
rtf-page "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw6001\\paperh10000\\margl0\\margr0\\margt0\\margb0\n{\\pard {\\b abcdefghijklmnopqrstuvwxyzabcd\\u233?}\\par}\n\\trowd\\trgaph108\\cellx6001\n{\\intbl 1\\cell}\\row\n{\\pard {\\b abcdefghijklmnopqrstuvwxyzabcd\\u233?}\\par}\n\\trowd\\trgaph108\\cellx6001\n{\\intbl 2\\cell}\\row\n{\\pard {\\b 'quoted'}\\par}\n\\trowd\\trgaph108\\cellx6001\n{\\intbl 3\\cell}\\row\n{\\pard {\\b c\x01t}\\par}\n\\trowd\\trgaph108\\cellx6001\n{\\intbl 4\\cell}\\row\n{\\pard {\\b \x01}\\par}\n\\trowd\\trgaph108\\cellx6001\n{\\intbl 5\\cell}\\row\n}\n"
rtf-tiny "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw12240\\paperh15840\\margl201\\margr201\\margt201\\margb201\n{\\pard {\\b abcdefghijklmnopqrstuvwxyzabcd\\u233?}\\par}\n\\trowd\\trgaph108\\cellx20\n{\\intbl 1\\cell}\\row\n{\\pard {\\b abcdefghijklmnopqrstuvwxyzabcd\\u233?}\\par}\n\\trowd\\trgaph108\\cellx20\n{\\intbl 2\\cell}\\row\n{\\pard {\\b 'quoted'}\\par}\n\\trowd\\trgaph108\\cellx20\n{\\intbl 3\\cell}\\row\n{\\pard {\\b c\x01t}\\par}\n\\trowd\\trgaph108\\cellx20\n{\\intbl 4\\cell}\\row\n{\\pard {\\b \x01}\\par}\n\\trowd\\trgaph108\\cellx20\n{\\intbl 5\\cell}\\row\n}\n"
docx body <w:body><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t>abcdefghijklmnopqrstuvwxyzabcdé</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"9360\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>1</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t>abcdefghijklmnopqrstuvwxyzabcdé</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"9360\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>2</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t>'quoted'</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"9360\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>3</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t>ct</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"9360\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>4</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t></w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"9360\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>5</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx-page body <w:body><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t>abcdefghijklmnopqrstuvwxyzabcdé</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"6001\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>1</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t>abcdefghijklmnopqrstuvwxyzabcdé</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"6001\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>2</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t>'quoted'</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"6001\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>3</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t>ct</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"6001\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>4</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t></w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"6001\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>5</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w=\"6001\" w:h=\"10000\"/><w:pgMar w:top=\"0\" w:right=\"0\" w:bottom=\"0\" w:left=\"0\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx-tiny body <w:body><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t>abcdefghijklmnopqrstuvwxyzabcdé</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"20\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>1</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t>abcdefghijklmnopqrstuvwxyzabcdé</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"20\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>2</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t>'quoted'</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"20\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>3</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t>ct</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"20\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>4</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:pStyle w:val=\"Caption\"/></w:pPr><w:r><w:t></w:t></w:r></w:p><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"20\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>5</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w=\"410\" w:h=\"15840\"/><w:pgMar w:top=\"201\" w:right=\"201\" w:bottom=\"201\" w:left=\"201\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
xlsx <sheets><sheet name=\"abcdefghijklmnopqrstuvwxyzabcdé\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"abcdefghijklmnopqrstuvwxyzabc 2\" sheetId=\"2\" r:id=\"rId2\"/><sheet name=\"quoted\" sheetId=\"3\" r:id=\"rId3\"/><sheet name=\"ct\" sheetId=\"4\" r:id=\"rId4\"/><sheet name=\"Table 5\" sheetId=\"5\" r:id=\"rId5\"/></sheets>
xlsx <sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c></row></sheetData>
xlsx <sheetData><row r=\"1\"><c r=\"A1\"><v>2</v></c></row></sheetData>
xlsx <sheetData><row r=\"1\"><c r=\"A1\"><v>3</v></c></row></sheetData>
xlsx <sheetData><row r=\"1\"><c r=\"A1\"><v>4</v></c></row></sheetData>
xlsx <sheetData><row r=\"1\"><c r=\"A1\"><v>5</v></c></row></sheetData>
pptx <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>abcdefghijklmnopqrstuvwxyzabcdé</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"3\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"819150\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>1</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"4\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"1346200\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>abcdefghijklmnopqrstuvwxyzabcdé</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"5\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"1822450\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>2</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"6\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"2349500\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>'quoted'</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"7\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"2825750\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>3</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"8\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"3352800\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>ct</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"9\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"3829050\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>4</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"10\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"4356100\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t></a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"11\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"4832350\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>5</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>
pptx-size <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"190519\" y=\"38418\"/><a:ext cx=\"3429343\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>abcdefghijklmnopqrstuvwxyzabcdé</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"3\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"190519\" y=\"362426\"/><a:ext cx=\"3429343\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"3429343\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>1</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"4\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"190519\" y=\"737235\"/><a:ext cx=\"3429343\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>abcdefghijklmnopqrstuvwxyzabcdé</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"5\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"190519\" y=\"1061244\"/><a:ext cx=\"3429343\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"3429343\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>2</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"6\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"190519\" y=\"1436053\"/><a:ext cx=\"3429343\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>'quoted'</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"7\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"190519\" y=\"1760061\"/><a:ext cx=\"3429343\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"3429343\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>3</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"8\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"190519\" y=\"2134870\"/><a:ext cx=\"3429343\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>ct</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"9\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"190519\" y=\"2458879\"/><a:ext cx=\"3429343\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"3429343\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>4</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"10\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"190519\" y=\"2833687\"/><a:ext cx=\"3429343\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t></a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"11\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"190519\" y=\"3157696\"/><a:ext cx=\"3429343\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"3429343\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>5</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>
pptx-size log "pptxwrite: slide content overflows its frame (clipped visually; content preserved)"
pptx-half <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>abcdefghijklmnopqrstuvwxyzabcdé</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"3\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"819150\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>1</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"4\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"1346200\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>abcdefghijklmnopqrstuvwxyzabcdé</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"5\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"1822450\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>2</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"6\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"2349500\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>'quoted'</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"7\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"2825750\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>3</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"8\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"3352800\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>ct</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"9\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"3829050\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>4</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"10\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"4356100\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t></a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"11\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"4832350\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>5</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>
pptx-flat <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>abcdefghijklmnopqrstuvwxyzabcdé</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"3\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"819150\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>1</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"4\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"1346200\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>abcdefghijklmnopqrstuvwxyzabcdé</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"5\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"1822450\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>2</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"6\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"2349500\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>'quoted'</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"7\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"2825750\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>3</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"8\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"3352800\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>ct</a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"9\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"3829050\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>4</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:sp><p:nvSpPr><p:cNvPr id=\"10\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"609600\" y=\"4356100\"/><a:ext cx=\"10972800\" cy=\"304800\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t></a:t></a:r></a:p></p:txBody></p:sp><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"11\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"4832350\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>5</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>
epub <ol>\n<li><a href=\"chap1.xhtml\">Chapter 1</a></li>\n</ol>
epub <body>\n<table>\n  <caption>abcdefghijklmnopqrstuvwxyzabcdé</caption>\n  <tbody>\n    <tr>\n      <td>1</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>abcdefghijklmnopqrstuvwxyzabcdé</caption>\n  <tbody>\n    <tr>\n      <td>2</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>'quoted'</caption>\n  <tbody>\n    <tr>\n      <td>3</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>ct</caption>\n  <tbody>\n    <tr>\n      <td>4</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption></caption>\n  <tbody>\n    <tr>\n      <td>5</td>\n    </tr>\n  </tbody>\n</table>\n</body>
epub-title <ol>\n<li><a href=\"chap1.xhtml\">Chapter 1</a></li>\n</ol>
epub-title <body>\n<table>\n  <caption>abcdefghijklmnopqrstuvwxyzabcdé</caption>\n  <tbody>\n    <tr>\n      <td>1</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>abcdefghijklmnopqrstuvwxyzabcdé</caption>\n  <tbody>\n    <tr>\n      <td>2</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>'quoted'</caption>\n  <tbody>\n    <tr>\n      <td>3</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption>ct</caption>\n  <tbody>\n    <tr>\n      <td>4</td>\n    </tr>\n  </tbody>\n</table>\n<table>\n  <caption></caption>\n  <tbody>\n    <tr>\n      <td>5</td>\n    </tr>\n  </tbody>\n</table>\n</body>
md-img "**abcdefghijklmnopqrstuvwxyzabcdé**\n\n| 1 |\n| --- |\n\n**abcdefghijklmnopqrstuvwxyzabcdé**\n\n| 2 |\n| --- |\n\n**'quoted'**\n\n| 3 |\n| --- |\n\n**c\x01t**\n\n| 4 |\n| --- |\n\n**\x01**\n\n| 5 |\n| --- |\n"
md-img log "markdown table: no header row; promoting first row to GFM header"
md-img log "markdown table: no header row; promoting first row to GFM header"
md-img log "markdown table: no header row; promoting first row to GFM header"
md-img log "markdown table: no header row; promoting first row to GFM header"
md-img log "markdown table: no header row; promoting first row to GFM header"
"#,
        ),
        // A later span takes a slot of an earlier one: the earlier cell has
        // no merged range (XLSX) and no span (PPTX); Go writes spans that
        // overlap.
        "fixed/span-overlap" => Some(
            r#"csv "a,big,big\nw,w,big\n"
tsv "a\tbig\tbig\nw\tw\tbig\n"
md "| a | big | big |\n| --- | --- | --- |\n| w | w | big |\n"
md log "markdown table: no header row; promoting first row to GFM header"
md60 "| a | big | big |\n| --- | --- | --- |\n| w | w | big |\n"
md60 log "markdown table: no header row; promoting first row to GFM header"
text "a  big  big\nw  w    big\n"
html "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body>\n<table>\n  <tbody>\n    <tr>\n      <td>a</td>\n      <td colspan=\"2\" rowspan=\"2\">big</td>\n    </tr>\n    <tr>\n      <td colspan=\"2\">w</td>\n    </tr>\n  </tbody>\n</table>\n</body>\n</html>\n"
html-frag "<table>\n  <tbody>\n    <tr>\n      <td>a</td>\n      <td colspan=\"2\" rowspan=\"2\">big</td>\n    </tr>\n    <tr>\n      <td colspan=\"2\">w</td>\n    </tr>\n  </tbody>\n</table>\n"
html-img "<table>\n  <tbody>\n    <tr>\n      <td>a</td>\n      <td colspan=\"2\" rowspan=\"2\">big</td>\n    </tr>\n    <tr>\n      <td colspan=\"2\">w</td>\n    </tr>\n  </tbody>\n</table>\n"
rtf "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw12240\\paperh15840\\margl1440\\margr1440\\margt1440\\margb1440\n\\trowd\\trgaph108\\cellx3120\\cellx6240\\cellx9360\n{\\intbl a\\cell}{\\intbl big\\cell}{\\intbl big\\cell}\\row\n\\trowd\\trgaph108\\cellx3120\\cellx6240\\cellx9360\n{\\intbl w\\cell}{\\intbl w\\cell}{\\intbl big\\cell}\\row\n}\n"
rtf-page "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw6001\\paperh10000\\margl0\\margr0\\margt0\\margb0\n\\trowd\\trgaph108\\cellx2000\\cellx4000\\cellx6000\n{\\intbl a\\cell}{\\intbl big\\cell}{\\intbl big\\cell}\\row\n\\trowd\\trgaph108\\cellx2000\\cellx4000\\cellx6000\n{\\intbl w\\cell}{\\intbl w\\cell}{\\intbl big\\cell}\\row\n}\n"
rtf-tiny "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw12240\\paperh15840\\margl201\\margr201\\margt201\\margb201\n\\trowd\\trgaph108\\cellx6\\cellx12\\cellx18\n{\\intbl a\\cell}{\\intbl big\\cell}{\\intbl big\\cell}\\row\n\\trowd\\trgaph108\\cellx6\\cellx12\\cellx18\n{\\intbl w\\cell}{\\intbl w\\cell}{\\intbl big\\cell}\\row\n}\n"
docx body <w:body><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"3120\"/><w:gridCol w:w=\"3120\"/><w:gridCol w:w=\"3120\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/><w:vMerge w:val=\"restart\"/></w:tcPr><w:p><w:r><w:t>big</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/></w:tcPr><w:p><w:r><w:t>w</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/><w:vMerge w:val=\"continue\"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx-page body <w:body><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"2000\"/><w:gridCol w:w=\"2000\"/><w:gridCol w:w=\"2000\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/><w:vMerge w:val=\"restart\"/></w:tcPr><w:p><w:r><w:t>big</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/></w:tcPr><w:p><w:r><w:t>w</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/><w:vMerge w:val=\"continue\"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w=\"6001\" w:h=\"10000\"/><w:pgMar w:top=\"0\" w:right=\"0\" w:bottom=\"0\" w:left=\"0\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx-tiny body <w:body><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"6\"/><w:gridCol w:w=\"6\"/><w:gridCol w:w=\"6\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/><w:vMerge w:val=\"restart\"/></w:tcPr><w:p><w:r><w:t>big</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/></w:tcPr><w:p><w:r><w:t>w</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/><w:vMerge w:val=\"continue\"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w=\"410\" w:h=\"15840\"/><w:pgMar w:top=\"201\" w:right=\"201\" w:bottom=\"201\" w:left=\"201\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
xlsx <sheets><sheet name=\"Table 1\" sheetId=\"1\" r:id=\"rId1\"/></sheets>
xlsx <sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t xml:space=\"preserve\">a</t></is></c><c r=\"B1\" t=\"inlineStr\"><is><t xml:space=\"preserve\">big</t></is></c></row><row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><t xml:space=\"preserve\">w</t></is></c></row></sheetData><mergeCells count=\"1\"><mergeCell ref=\"A2:B2\"/></mergeCells>
pptx <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"2\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"711200\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"3657600\"/><a:gridCol w=\"3657600\"/><a:gridCol w=\"3657600\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>a</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>big</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr><a:tr h=\"355600\"><a:tc gridSpan=\"2\"><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>w</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc hMerge=\"1\"><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>
pptx-size <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"2\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"190519\" y=\"38418\"/><a:ext cx=\"3429343\" cy=\"711200\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"1143114\"/><a:gridCol w=\"1143114\"/><a:gridCol w=\"1143114\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>a</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>big</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr><a:tr h=\"355600\"><a:tc gridSpan=\"2\"><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>w</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc hMerge=\"1\"><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>
pptx-size log "pptxwrite: slide content overflows its frame (clipped visually; content preserved)"
pptx-half <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"2\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"711200\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"3657600\"/><a:gridCol w=\"3657600\"/><a:gridCol w=\"3657600\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>a</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>big</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr><a:tr h=\"355600\"><a:tc gridSpan=\"2\"><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>w</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc hMerge=\"1\"><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>
pptx-flat <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"2\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"711200\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"3657600\"/><a:gridCol w=\"3657600\"/><a:gridCol w=\"3657600\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>a</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>big</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr><a:tr h=\"355600\"><a:tc gridSpan=\"2\"><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>w</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc hMerge=\"1\"><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>
epub <ol>\n<li><a href=\"chap1.xhtml\">Chapter 1</a></li>\n</ol>
epub <body>\n<table>\n  <tbody>\n    <tr>\n      <td>a</td>\n      <td colspan=\"2\" rowspan=\"2\">big</td>\n    </tr>\n    <tr>\n      <td colspan=\"2\">w</td>\n    </tr>\n  </tbody>\n</table>\n</body>
epub-title <ol>\n<li><a href=\"chap1.xhtml\">Chapter 1</a></li>\n</ol>
epub-title <body>\n<table>\n  <tbody>\n    <tr>\n      <td>a</td>\n      <td colspan=\"2\" rowspan=\"2\">big</td>\n    </tr>\n    <tr>\n      <td colspan=\"2\">w</td>\n    </tr>\n  </tbody>\n</table>\n</body>
md-img "| a | big | big |\n| --- | --- | --- |\n| w | w | big |\n"
md-img log "markdown table: no header row; promoting first row to GFM header"
"#,
        ),
        // The blocks of a PPTX table cell are paragraphs; Go joins their
        // text with nothing between them.
        "fixed/pptx-cell-blocks" => Some(
            r#"csv "one twothree,\n"
tsv "one twothree\t\n"
md "| one <br> twothree |  |\n| --- | --- |\n"
md log "markdown table: no header row; promoting first row to GFM header"
md60 "| one <br> twothree |  |\n| --- | --- |\n"
md60 log "markdown table: no header row; promoting first row to GFM header"
text "one twothree\n"
html "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body>\n<table>\n  <tbody>\n    <tr>\n      <td>one<br>twothree</td>\n      <td></td>\n    </tr>\n  </tbody>\n</table>\n</body>\n</html>\n"
html-frag "<table>\n  <tbody>\n    <tr>\n      <td>one<br>twothree</td>\n      <td></td>\n    </tr>\n  </tbody>\n</table>\n"
html-img "<table>\n  <tbody>\n    <tr>\n      <td>one<br>twothree</td>\n      <td></td>\n    </tr>\n  </tbody>\n</table>\n"
rtf "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw12240\\paperh15840\\margl1440\\margr1440\\margt1440\\margb1440\n\\trowd\\trgaph108\\cellx4680\\cellx9360\n{\\intbl one\\line twothree\\cell}{\\intbl \\cell}\\row\n}\n"
rtf-page "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw6001\\paperh10000\\margl0\\margr0\\margt0\\margb0\n\\trowd\\trgaph108\\cellx3000\\cellx6000\n{\\intbl one\\line twothree\\cell}{\\intbl \\cell}\\row\n}\n"
rtf-tiny "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw12240\\paperh15840\\margl201\\margr201\\margt201\\margb201\n\\trowd\\trgaph108\\cellx10\\cellx20\n{\\intbl one\\line twothree\\cell}{\\intbl \\cell}\\row\n}\n"
docx body <w:body><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"4680\"/><w:gridCol w:w=\"4680\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>one</w:t></w:r></w:p><w:p><w:r><w:t>two</w:t></w:r></w:p><w:p><w:r><w:t>three</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx-page body <w:body><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"3000\"/><w:gridCol w:w=\"3000\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>one</w:t></w:r></w:p><w:p><w:r><w:t>two</w:t></w:r></w:p><w:p><w:r><w:t>three</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w=\"6001\" w:h=\"10000\"/><w:pgMar w:top=\"0\" w:right=\"0\" w:bottom=\"0\" w:left=\"0\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx-tiny body <w:body><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"10\"/><w:gridCol w:w=\"10\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>one</w:t></w:r></w:p><w:p><w:r><w:t>two</w:t></w:r></w:p><w:p><w:r><w:t>three</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w=\"410\" w:h=\"15840\"/><w:pgMar w:top=\"201\" w:right=\"201\" w:bottom=\"201\" w:left=\"201\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
xlsx <sheets><sheet name=\"Table 1\" sheetId=\"1\" r:id=\"rId1\"/></sheets>
xlsx <sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t xml:space=\"preserve\">one twothree</t></is></c></row></sheetData>
pptx <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"2\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"5486400\"/><a:gridCol w=\"5486400\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>one</a:t></a:r></a:p><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>two</a:t></a:r></a:p><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>three</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>
pptx-size <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"2\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"190519\" y=\"38418\"/><a:ext cx=\"3429343\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"1714671\"/><a:gridCol w=\"1714671\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>one</a:t></a:r></a:p><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>two</a:t></a:r></a:p><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>three</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>
pptx-half <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"2\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"5486400\"/><a:gridCol w=\"5486400\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>one</a:t></a:r></a:p><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>two</a:t></a:r></a:p><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>three</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>
pptx-flat <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"2\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"355600\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"5486400\"/><a:gridCol w=\"5486400\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>one</a:t></a:r></a:p><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>two</a:t></a:r></a:p><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>three</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree>
epub <ol>\n<li><a href=\"chap1.xhtml\">Chapter 1</a></li>\n</ol>
epub <body>\n<table>\n  <tbody>\n    <tr>\n      <td>one<br/>twothree</td>\n      <td></td>\n    </tr>\n  </tbody>\n</table>\n</body>
epub-title <ol>\n<li><a href=\"chap1.xhtml\">Chapter 1</a></li>\n</ol>
epub-title <body>\n<table>\n  <tbody>\n    <tr>\n      <td>one<br/>twothree</td>\n      <td></td>\n    </tr>\n  </tbody>\n</table>\n</body>
md-img "| one <br> twothree |  |\n| --- | --- |\n"
md-img log "markdown table: no header row; promoting first row to GFM header"
"#,
        ),
        "fixed/cell-image-export" => Some(
            r#"csv "h\np\n"
tsv "h\np\n"
md "| h |\n| --- |\n| ![p](data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==) |\n"
md60 "| h |\n| --- |\n| ![p](data:image/png;base64,iVBORw0KGgoAAAANS"
text "h\np\n"
html "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body>\n<table>\n  <thead>\n    <tr>\n      <th>h</th>\n    </tr>\n  </thead>\n  <tbody>\n    <tr>\n      <td><img src=\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==\" alt=\"p\"></td>\n    </tr>\n  </tbody>\n</table>\n</body>\n</html>\n"
html-frag "<table>\n  <thead>\n    <tr>\n      <th>h</th>\n    </tr>\n  </thead>\n  <tbody>\n    <tr>\n      <td><img src=\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==\" alt=\"p\"></td>\n    </tr>\n  </tbody>\n</table>\n"
html-img "<table>\n  <thead>\n    <tr>\n      <th>h</th>\n    </tr>\n  </thead>\n  <tbody>\n    <tr>\n      <td><img src=\"pics/6b7fa434f92a.png\" alt=\"p\"></td>\n    </tr>\n  </tbody>\n</table>\nfile 6b7fa434f92a.png 70 6b7fa434\n"
rtf "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw12240\\paperh15840\\margl1440\\margr1440\\margt1440\\margb1440\n\\trowd\\trgaph108\\trhdr\\cellx9360\n{\\intbl {\\b h}\\cell}\\row\n\\trowd\\trgaph108\\cellx9360\n{\\intbl {\\pict\\pngblip\\picwgoal15\\pichgoal15 png 1x1 185768be}\\cell}\\row\n}\n"
rtf-page "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw6001\\paperh10000\\margl0\\margr0\\margt0\\margb0\n\\trowd\\trgaph108\\trhdr\\cellx6001\n{\\intbl {\\b h}\\cell}\\row\n\\trowd\\trgaph108\\cellx6001\n{\\intbl {\\pict\\pngblip\\picwgoal15\\pichgoal15 png 1x1 185768be}\\cell}\\row\n}\n"
rtf-tiny "{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n{\\colortbl ;\\red5\\green99\\blue193;}\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 heading 2;}{\\s3 heading 3;}{\\s4 heading 4;}{\\s5 heading 5;}{\\s6 heading 6;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}}\n\\paperw12240\\paperh15840\\margl201\\margr201\\margt201\\margb201\n\\trowd\\trgaph108\\trhdr\\cellx20\n{\\intbl {\\b h}\\cell}\\row\n\\trowd\\trgaph108\\cellx20\n{\\intbl {\\pict\\pngblip\\picwgoal15\\pichgoal15 png 1x1 185768be}\\cell}\\row\n}\n"
docx body <w:body><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"9360\"/></w:tblGrid><w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>h</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"><wp:extent cx=\"9525\" cy=\"9525\"/><wp:docPr id=\"1\" name=\"Picture 1\" descr=\"p\"/><a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:nvPicPr><pic:cNvPr id=\"1\" name=\"Picture 1\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rId1\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"9525\" cy=\"9525\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx part word/media/image1.png png 1x1 185768be
docx-page body <w:body><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"6001\"/></w:tblGrid><w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>h</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"><wp:extent cx=\"9525\" cy=\"9525\"/><wp:docPr id=\"1\" name=\"Picture 1\" descr=\"p\"/><a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:nvPicPr><pic:cNvPr id=\"1\" name=\"Picture 1\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rId1\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"9525\" cy=\"9525\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w=\"6001\" w:h=\"10000\"/><w:pgMar w:top=\"0\" w:right=\"0\" w:bottom=\"0\" w:left=\"0\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx-page part word/media/image1.png png 1x1 185768be
docx-tiny body <w:body><w:tbl><w:tblPr><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"20\"/></w:tblGrid><w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>h</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"><wp:extent cx=\"9525\" cy=\"9525\"/><wp:docPr id=\"1\" name=\"Picture 1\" descr=\"p\"/><a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:nvPicPr><pic:cNvPr id=\"1\" name=\"Picture 1\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rId1\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"9525\" cy=\"9525\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w=\"410\" w:h=\"15840\"/><w:pgMar w:top=\"201\" w:right=\"201\" w:bottom=\"201\" w:left=\"201\" w:header=\"720\" w:footer=\"720\"/></w:sectPr></w:body>
docx-tiny part word/media/image1.png png 1x1 185768be
xlsx <sheets><sheet name=\"Table 1\" sheetId=\"1\" r:id=\"rId1\"/></sheets>
xlsx <sheetData><row r=\"1\"><c r=\"A1\" s=\"1\" t=\"inlineStr\"><is><t xml:space=\"preserve\">h</t></is></c></row><row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><t xml:space=\"preserve\">p</t></is></c></row></sheetData>
pptx <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"2\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"711200\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>h</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:pic><p:nvPicPr><p:cNvPr id=\"3\" name=\"Picture\" descr=\"p\"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rId100\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x=\"609600\" y=\"1225550\"/><a:ext cx=\"9525\" cy=\"9525\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree>
pptx part ppt/media/image1.png png 1x1 185768be
pptx-size <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"2\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"190519\" y=\"38418\"/><a:ext cx=\"3429343\" cy=\"711200\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"3429343\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>h</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:pic><p:nvPicPr><p:cNvPr id=\"3\" name=\"Picture\" descr=\"p\"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rId100\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x=\"190519\" y=\"768826\"/><a:ext cx=\"9525\" cy=\"9525\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree>
pptx-size part ppt/media/image1.png png 1x1 185768be
pptx-size log "pptxwrite: slide content overflows its frame (clipped visually; content preserved)"
pptx-half <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"2\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"711200\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>h</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:pic><p:nvPicPr><p:cNvPr id=\"3\" name=\"Picture\" descr=\"p\"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rId100\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x=\"609600\" y=\"1225550\"/><a:ext cx=\"9525\" cy=\"9525\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree>
pptx-half part ppt/media/image1.png png 1x1 185768be
pptx-flat <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"2\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"609600\" y=\"342900\"/><a:ext cx=\"10972800\" cy=\"711200\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr/><a:tblGrid><a:gridCol w=\"10972800\"/></a:tblGrid><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>h</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc></a:tr><a:tr h=\"355600\"><a:tc><a:txBody><a:bodyPr/><a:p><a:pPr><a:buNone/></a:pPr></a:p></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame><p:pic><p:nvPicPr><p:cNvPr id=\"3\" name=\"Picture\" descr=\"p\"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rId100\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x=\"609600\" y=\"1225550\"/><a:ext cx=\"9525\" cy=\"9525\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree>
pptx-flat part ppt/media/image1.png png 1x1 185768be
epub <ol>\n<li><a href=\"chap1.xhtml\">Chapter 1</a></li>\n</ol>
epub <body>\n<table>\n  <thead>\n    <tr>\n      <th>h</th>\n    </tr>\n  </thead>\n  <tbody>\n    <tr>\n      <td><img src=\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==\" alt=\"p\"/></td>\n    </tr>\n  </tbody>\n</table>\n</body>
epub-title <ol>\n<li><a href=\"chap1.xhtml\">Chapter 1</a></li>\n</ol>
epub-title <body>\n<table>\n  <thead>\n    <tr>\n      <th>h</th>\n    </tr>\n  </thead>\n  <tbody>\n    <tr>\n      <td><img src=\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==\" alt=\"p\"/></td>\n    </tr>\n  </tbody>\n</table>\n</body>
md-img "| h |\n| --- |\n| ![p](imgs/6b7fa434f92a.png) |\nfile 6b7fa434f92a.png 70 6b7fa434\n"
"#,
        ),
        _ => None,
    }
}

/// The transcript of a `fixed/` case with each DOCX output as its
/// document body and its media parts: the other parts are the same for
/// each document.
type WantRule = fn(&str) -> String;

/// Go defects not copied, as changes of the Go transcript. Each rule
/// counts the cases it changes.
const WANT_RULES: [(&str, WantRule); 3] = [
    ("xml-chars", xml_chars),
    ("xlsx-non-finite", xlsx_non_finite),
    ("xlsx-overlap", xlsx_overlap),
];

/// `f` applied to each line of the package writers (DOCX, XLSX).
fn package_lines(want: &str, f: impl Fn(&str) -> String) -> String {
    want.lines()
        .map(|l| {
            let pkg = ["docx", "xlsx ", "pptx", "epub"]
                .iter()
                .any(|p| l.starts_with(p));
            let l = if pkg && !l.contains(" log ") {
                f(l)
            } else {
                l.to_string()
            };
            l + "\n"
        })
        .collect()
}

/// Rule xml-chars: Go writes the characters that XML 1.0 does not allow
/// into the parts of a package, and a consumer cannot read the part. The
/// port drops them. The transcript has them as Go `%q` escapes.
fn xml_chars(want: &str) -> String {
    package_lines(want, |l| {
        let b = l.as_bytes();
        let mut out = String::with_capacity(l.len());
        let mut i = 0;
        while i < b.len() {
            if b[i] != b'\\' {
                let c = l[i..].chars().next().unwrap_or_default();
                out.push(c);
                i += c.len_utf8();
                continue;
            }
            let rest = &l[i + 1..];
            let drop = match rest.as_bytes().first() {
                Some(b'a' | b'b' | b'f' | b'v') => 2,
                Some(b'x') => match u8::from_str_radix(rest.get(1..3).unwrap_or(""), 16) {
                    Ok(v) if v < 0x20 && !matches!(v, 9 | 10 | 13) => 4,
                    _ => 0,
                },
                Some(b'u') if matches!(rest.get(1..5), Some("fffe" | "ffff")) => 6,
                _ => 0,
            };
            if drop > 0 {
                i += drop;
            } else {
                out.push_str(&l[i..(i + 2).min(l.len())]);
                i += 2;
            }
        }
        out
    })
}

/// Rule xlsx-non-finite: Go writes the text NaN, +Inf and -Inf as number
/// cells, which Excel cannot read; the port writes text.
fn xlsx_non_finite(want: &str) -> String {
    package_lines(want, |l| {
        let mut l = l.to_string();
        for tok in ["NaN", "+Inf", "-Inf"] {
            l = l.replace(
                &format!(r#"\"><v>{tok}</v></c>"#),
                &format!(r#"\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{tok}</t></is></c>"#),
            );
        }
        l
    })
}

/// Rule xlsx-overlap: a later span can take slots of an earlier one; Go
/// then writes merged ranges that overlap, which Excel does not accept.
/// The port drops the range of a cell that does not own all its slots,
/// which is each range that overlaps a later range.
fn xlsx_overlap(want: &str) -> String {
    fn cell(r: &str) -> (u32, u32) {
        let split = r.find(|c: char| c.is_ascii_digit()).unwrap_or(r.len());
        let col = r[..split]
            .bytes()
            .fold(0, |n, b| n * 26 + u32::from(b - b'A' + 1));
        (col, r[split..].parse().unwrap_or(0))
    }
    fn rect(m: &str) -> ((u32, u32), (u32, u32)) {
        let (a, b) = m.split_once(':').unwrap_or((m, m));
        (cell(a), cell(b))
    }
    let overlap = |x: &str, y: &str| {
        let ((xc0, xr0), (xc1, xr1)) = rect(x);
        let ((yc0, yr0), (yc1, yr1)) = rect(y);
        xc0 <= yc1 && yc0 <= xc1 && xr0 <= yr1 && yr0 <= xr1
    };
    package_lines(want, |l| {
        let mut out = String::new();
        let mut rest = l;
        while let Some(i) = rest.find("<mergeCells count=") {
            out.push_str(&rest[..i]);
            let end = rest[i..]
                .find("</mergeCells>")
                .map_or(rest.len(), |j| i + j + "</mergeCells>".len());
            let refs: Vec<&str> = rest[i..end]
                .split(r#"<mergeCell ref=\""#)
                .skip(1)
                .filter_map(|p| p.split_once(r#"\""#).map(|(r, _)| r))
                .collect();
            let kept: Vec<&str> = refs
                .iter()
                .enumerate()
                .filter(|(k, r)| !refs[k + 1..].iter().any(|later| overlap(r, later)))
                .map(|(_, r)| *r)
                .collect();
            if !kept.is_empty() {
                let _ = write!(out, r#"<mergeCells count=\"{}\">"#, kept.len());
                for r in kept {
                    let _ = write!(out, r#"<mergeCell ref=\"{r}\"/>"#);
                }
                out.push_str("</mergeCells>");
            }
            rest = &rest[end..];
        }
        out.push_str(rest);
        out
    })
}

fn docx_view(tr: &str) -> String {
    let mut out = String::new();
    for line in tr.lines() {
        let Some((writer, rest)) = line.split_once(' ') else {
            out.push_str(line);
            out.push('\n');
            continue;
        };
        if !["docx", "xlsx", "pptx", "epub"]
            .iter()
            .any(|p| writer.starts_with(p))
            || !rest.starts_with('"')
        {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        if writer.starts_with("epub") && rest.starts_with('"') {
            let mut parts = rest;
            while let Some(i) = parts.find("part OEBPS/").and_then(|k| {
                parts[k..]
                    .find("<ol>")
                    .or(parts[k..].find("<body>"))
                    .map(|j| k + j)
            }) {
                let close = if parts[i..].starts_with("<ol>") {
                    "</ol>"
                } else {
                    "</body>"
                };
                let end = parts[i..]
                    .find(close)
                    .map_or(parts.len(), |j| i + j + close.len());
                let _ = writeln!(out, "{writer} {}", &parts[i..end]);
                parts = &parts[end..];
            }
            continue;
        }
        if writer.starts_with("pptx") && rest.starts_with('"') {
            let mut slides = rest;
            while let Some(i) = slides
                .find("part ppt/slides/slide")
                .and_then(|k| slides[k..].find("<p:spTree>").map(|j| k + j))
            {
                let end = slides[i..]
                    .find("</p:spTree>")
                    .map_or(slides.len(), |j| i + j + "</p:spTree>".len());
                let _ = writeln!(out, "{writer} {}", &slides[i..end]);
                slides = &slides[end..];
            }
            let mut media = rest;
            while let Some(i) = media.find("part ppt/media/") {
                let end = media[i..].find("\\n").map_or(media.len(), |j| i + j);
                let _ = writeln!(out, "{writer} {}", &media[i..end]);
                media = &media[end..];
            }
            continue;
        }
        if writer == "xlsx" && rest.starts_with('"') {
            let (a, b) = (rest.find("<sheets>"), rest.find("</sheets>"));
            if let (Some(a), Some(b)) = (a, b) {
                let _ = writeln!(out, "xlsx {}", &rest[a..b + "</sheets>".len()]);
            }
            let mut sheets = rest;
            while let Some(i) = sheets.find("<sheetData") {
                let end = sheets[i..]
                    .find("</worksheet>")
                    .map_or(sheets.len(), |j| i + j);
                let _ = writeln!(out, "xlsx {}", &sheets[i..end]);
                sheets = &sheets[end..];
            }
            continue;
        }
        let body = match (rest.find("<w:body>"), rest.find("</w:body>")) {
            (Some(a), Some(b)) => &rest[a..b + "</w:body>".len()],
            _ => rest,
        };
        let _ = writeln!(out, "{writer} body {body}");
        let mut media = rest;
        while let Some(i) = media.find("part word/media/") {
            let end = media[i..].find("\\n").map_or(media.len(), |j| i + j);
            let _ = writeln!(out, "{writer} {}", &media[i..end]);
            media = &media[end..];
        }
    }
    out
}

/// A line `<writer> skipped <rule>`: the output of the writer is not
/// compared, by the rule.
fn skip_line(line: &str) -> Option<(&str, &str)> {
    let (writer, rest) = line.split_once(' ')?;
    let rule = rest.strip_prefix("skipped ")?;
    WRITERS
        .iter()
        .any(|(w, _)| *w == writer)
        .then_some((writer, rule))
}

/// The transcript with the lines of one writer replaced by `line`, in
/// the place of the first.
fn replace_writer(tr: &str, writer: &str, line: &str) -> String {
    let prefix = format!("{writer} ");
    let mut out = String::new();
    let mut done = false;
    for l in tr.lines() {
        if l.starts_with(&prefix) {
            if !done {
                out.push_str(line);
                out.push('\n');
                done = true;
            }
        } else {
            out.push_str(l);
            out.push('\n');
        }
    }
    out
}

/// An open error where Go has a Go XML error and Rust has the text of its
/// own XML reader after the same context (the rule of `common/mod.rs`).
fn xml_error_text(want: &str, got: &str) -> bool {
    let (w, g) = (want.trim_end(), got.trim_end());
    if w.contains('\n') || g.contains('\n') || !w.starts_with("open: ") {
        return false;
    }
    let Some(i) = w.find("XML syntax error").or_else(|| w.find("xml: ")) else {
        return false;
    };
    g.len() > i && g.starts_with(&w[..i])
}

/// Rule `image-decode-text`: a log line of an image that a writer cannot
/// decode has the error text of the Rust decoder (the image crates), not of
/// Go `image.DecodeConfig`. The line is compared up to the error text.
fn image_decode_text(line: &str) -> String {
    const MARK: &str = "decoding image \\\"";
    let Some(i) = line.find(MARK) else {
        return line.to_string();
    };
    let start = i + MARK.len();
    let Some(j) = line[start..].find("\\\": ") else {
        return line.to_string();
    };
    let end = start + j + 4;
    let tail = line.rfind("; keeping alt text").unwrap_or(line.len());
    format!("{}<error>{}", &line[..end], &line[tail..])
}

/// Rule `rtf-cell-blocks`: Go writes the blocks of a table cell with
/// nothing between them, Rust with `\line`. The RTF lines are compared
/// without the `\line ` controls in a cell (in the quoted transcript).
fn rtf_cell_blocks(t: &str) -> String {
    let mut out = String::new();
    for line in t.lines() {
        if !line.starts_with("rtf") {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        let mut rest = line;
        while let Some(i) = rest.find("{\\\\intbl ") {
            out.push_str(&rest[..i]);
            let end = rest[i..].find("\\\\cell}").map_or(rest.len(), |j| i + j);
            out.push_str(&join_cell_blocks(&rest[i..end]));
            rest = &rest[end..];
        }
        out.push_str(rest);
        out.push('\n');
    }
    out
}

/// The blocks of a quoted RTF cell joined as Go joins them: the `\\line `
/// removed, and a group that ends before it joined to a group with the
/// same controls after it.
fn join_cell_blocks(cell: &str) -> String {
    const LINE: &str = "\\\\line ";
    let mut s = cell.to_string();
    while let Some(i) = s.find(LINE) {
        let (before, after) = (&s[..i], &s[i + LINE.len()..]);
        let open = before.rfind('{').map(|k| &before[k..]);
        let group = open
            .filter(|g| g.ends_with('}'))
            .and_then(|g| g.find(' ').map(|sp| &g[..=sp]));
        s = match group {
            Some(controls) if after.starts_with(controls) => {
                format!(
                    "{}{}",
                    &before[..before.len() - 1],
                    &after[controls.len()..]
                )
            }
            _ => format!("{before}{after}"),
        };
    }
    s
}

fn image_decode_texts(t: &str) -> String {
    t.lines().map(|l| image_decode_text(l) + "\n").collect()
}

#[test]
fn writers() {
    let Ok(dir) = std::env::var("OMNIDOC_RECORD_DIR") else {
        return;
    };
    let data = std::fs::read(format!("{dir}/write.bin")).expect("write.bin");
    let mut r = Reader(&data);
    let n = r.u32();
    let (mut differences, mut fixed_count, mut xml_texts) = (0, 0, 0);
    let mut with_tables = 0;
    let mut skipped = std::collections::BTreeMap::<String, usize>::new();
    for _ in 0..n {
        let name = r.text();
        let format = Format::parse(&r.text()).unwrap();
        let joined = r.text();
        let count = r.u32() as usize;
        let sheets: Vec<String> = if count == 0 {
            Vec::new()
        } else {
            joined.split('\0').map(str::to_string).collect()
        };
        let input = r.bytes();
        let mut want = r.text();
        if let Some(rule) = fixed(&name) {
            assert_eq!(want, "fixed\n", "{name}");
            want = rule.to_string();
            fixed_count += 1;
        }
        // Rule docx-data-uri: Go wrote with a loader of data: URLs, as Rust
        // loads them (Go `portDocxWrite`).
        let rule_line = |l: &str| l.ends_with(" log \"rule docx-data-uri\"");
        let n_rule = want.lines().filter(|l| rule_line(l)).count();
        if n_rule > 0 {
            *skipped.entry("docx-data-uri".into()).or_default() += n_rule;
            want = want
                .lines()
                .filter(|l| !rule_line(l))
                .map(|l| format!("{l}\n"))
                .collect();
        }
        for (rule, apply) in WANT_RULES {
            let fixed = apply(&want);
            if fixed != want {
                *skipped.entry(rule.into()).or_default() += 1;
                want = fixed;
            }
        }
        let mut got = transcript(&name, format, input, &sheets);
        if name.starts_with("fixed/") {
            got = docx_view(&got);
        }
        for line in want.lines() {
            let Some((writer, rule)) = skip_line(line) else {
                continue;
            };
            *skipped.entry(rule.to_string()).or_insert(0) += 1;
            got = replace_writer(&got, writer, line);
        }
        with_tables += usize::from(
            got.lines()
                .any(|l| l.starts_with("csv \"") && l != "csv \"\""),
        );
        if got != want && xml_error_text(&want, &got) {
            xml_texts += 1;
        } else if got != want && image_decode_texts(&got) == image_decode_texts(&want) {
            *skipped.entry("image-decode-text".into()).or_default() += 1;
        } else if got != want && rtf_cell_blocks(&got) == want {
            *skipped.entry("rtf-cell-blocks".into()).or_default() += 1;
        } else if got != want {
            differences += 1;
            if name.starts_with("fixed/") {
                eprintln!("{name} Rust transcript:\n{got}");
            }
            let line = got
                .lines()
                .zip(want.lines())
                .find(|(g, w)| g != w)
                .map(|(g, w)| {
                    // The area around the first character that differs.
                    let k = g.bytes().zip(w.bytes()).take_while(|(a, b)| a == b).count();
                    let area = |t: &str| {
                        let mut a = k.saturating_sub(200);
                        while !t.is_char_boundary(a) {
                            a -= 1;
                        }
                        let mut b = (k + 200).min(t.len());
                        while !t.is_char_boundary(b) {
                            b += 1;
                        }
                        t[a..b].to_string()
                    };
                    format!("got  {}\nwant {}", area(g), area(w))
                })
                .unwrap_or_else(|| {
                    format!(
                        "got {} lines, want {}",
                        got.lines().count(),
                        want.lines().count()
                    )
                });
            eprintln!("{name}:\n{line}");
        }
    }
    eprintln!(
        "write.bin: {n} cases ({with_tables} with CSV output, {fixed_count} fixed, {xml_texts} XML error texts by rule), {differences} differ"
    );
    eprintln!("by rule: {skipped:?}");
    assert_eq!(differences, 0);
}
