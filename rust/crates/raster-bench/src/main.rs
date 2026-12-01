//! Replays Go-recorded Device ops (`.odr`) on the Rust raster backend and
//! reports time and pixel difference from the Go render (parity unit 2).
//!
//!     raster-bench <record-dir> [--iters N] [--png-out DIR] [--filter SUBSTR] [--hist]
//!                  [--limit PERCENT --allow FILE]
//!
//! With `--limit`, the exit status is a failure if a page differs on more
//! than PERCENT of its pixels and its name is not in the allow file (one name
//! for each line; `#` starts a comment). A name in the allow file that is at
//! or below the limit is also a failure, so the file cannot go stale.

use omnidoc_odr as odr;

use std::path::{Path, PathBuf};
use std::time::Instant;

use odr::Recording;

/// The golden-image tolerance of the Go suite (docs/TESTING.md): a pixel
/// differs if a channel is more than 4 away; a page passes below 0.2 %.
const CHANNEL_TOLERANCE: i16 = 4;
const PIXEL_BUDGET: f64 = 0.002;

type Run = fn(&Recording) -> Vec<u8>;

fn run_raster(rec: &Recording) -> Vec<u8> {
    let mut dev = omnidoc_raster::RasterDevice::new(rec.width, rec.height, rec.background)
        .expect("device size");
    odr::replay(&rec.ops, &mut dev, &mut odr::Masks::new());
    dev.finish().data
}

const BACKENDS: [(&str, Run); 1] = [("rust", run_raster)];

fn median_ms(rec: &Recording, run: Run, iters: usize) -> (f64, Vec<u8>) {
    let mut out = run(rec); // warm-up
    let mut times: Vec<f64> = (0..iters)
        .map(|_| {
            let t = Instant::now();
            out = run(rec);
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    (times[times.len() / 2], out)
}

fn read_png(path: &Path) -> Result<(u32, u32, Vec<u8>), String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut dec = png::Decoder::new(std::io::BufReader::new(file));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().map_err(|e| e.to_string())?;
    let size = reader.output_buffer_size().ok_or("png too large")?;
    let mut buf = vec![0; size];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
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
        other => return Err(format!("unsupported png color type {other:?}")),
    };
    Ok((info.width, info.height, rgba))
}

fn write_png(path: &Path, w: u32, h: u32, premul: &[u8]) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer
        .write_image_data(&unpremultiply(premul))
        .map_err(|e| e.to_string())
}

fn unpremultiply(premul: &[u8]) -> Vec<u8> {
    let mut out = premul.to_vec();
    for p in out.chunks_exact_mut(4) {
        let a = u32::from(p[3]);
        if a != 0 && a != 255 {
            for c in &mut p[..3] {
                *c = (u32::from(*c) * 255 / a).min(255) as u8;
            }
        }
    }
    out
}

/// The fraction of pixels where a channel differs by more than the tolerance.
fn diff_fraction(reference: &[u8], premul: &[u8]) -> f64 {
    let got = unpremultiply(premul);
    if reference.len() != got.len() || got.is_empty() {
        return 1.0;
    }
    let bad = reference
        .chunks_exact(4)
        .zip(got.chunks_exact(4))
        .filter(|(a, b)| {
            a.iter()
                .zip(b.iter())
                .any(|(&x, &y)| (i16::from(x) - i16::from(y)).abs() > CHANNEL_TOLERANCE)
        })
        .count();
    bad as f64 / (got.len() / 4) as f64
}

struct Args {
    dir: PathBuf,
    iters: usize,
    png_out: Option<PathBuf>,
    filter: Option<String>,
    hist: bool,
    limit: Option<f64>,
    allow: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        dir: PathBuf::new(),
        iters: 5,
        png_out: None,
        filter: None,
        hist: false,
        limit: None,
        allow: None,
    };
    let mut it = std::env::args().skip(1);
    let mut dir = None;
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--iters" => {
                args.iters = value("--iters")?
                    .parse()
                    .map_err(|e| format!("--iters: {e}"))?
            }
            "--png-out" => args.png_out = Some(value("--png-out")?.into()),
            "--filter" => args.filter = Some(value("--filter")?),
            "--hist" => args.hist = true,
            "--limit" => {
                args.limit = Some(
                    value("--limit")?
                        .parse()
                        .map_err(|e| format!("--limit: {e}"))?,
                );
            }
            "--allow" => args.allow = Some(value("--allow")?.into()),
            _ if dir.is_none() => dir = Some(PathBuf::from(a)),
            other => return Err(format!("unexpected argument {other}")),
        }
    }
    args.dir = dir.ok_or(
        "usage: raster-bench <record-dir> [--iters N] [--png-out DIR] [--filter SUBSTR] [--hist] [--limit PERCENT --allow FILE]",
    )?;
    if args.iters == 0 {
        return Err("--iters must be 1 or more".into());
    }
    Ok(args)
}

fn main() -> Result<(), String> {
    let args = parse_args()?;
    let manifest = std::fs::read_to_string(args.dir.join("manifest.tsv"))
        .map_err(|e| format!("manifest.tsv: {e}"))?;
    if let Some(dir) = &args.png_out {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }

    print!("page\tops\tgo_ms");
    for (name, _) in BACKENDS {
        print!("\t{name}_ms\t{name}_diff%");
    }
    println!();

    let allowed: std::collections::BTreeSet<String> = match &args.allow {
        None => Default::default(),
        Some(path) => std::fs::read_to_string(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .lines()
            .map(|l| l.split('#').next().unwrap_or("").trim().to_string())
            .filter(|l| !l.is_empty())
            .collect(),
    };
    let mut over_limit = Vec::new();
    let mut stale_allow = Vec::new();

    let mut pages = 0usize;
    let mut go_total = 0.0;
    let mut totals = [0.0f64; BACKENDS.len()];
    let mut log_ratio = [0.0f64; BACKENDS.len()];
    let mut within = [0usize; BACKENDS.len()];
    let mut wins = [0usize; BACKENDS.len()];

    for line in manifest.lines().filter(|l| !l.is_empty()) {
        let f: Vec<&str> = line.split('\t').collect();
        let [name, _, _, _, go_ms] = f[..] else {
            return Err(format!("bad manifest line: {line}"));
        };
        if args.filter.as_deref().is_some_and(|s| !name.contains(s)) {
            continue;
        }
        let go_ms: f64 = go_ms.parse().map_err(|e| format!("{name}: {e}"))?;
        let bytes = std::fs::read(args.dir.join(format!("{name}.odr")))
            .map_err(|e| format!("{name}.odr: {e}"))?;
        let rec = odr::parse(&bytes).map_err(|e| format!("{name}.odr: {e}"))?;
        drop(bytes);
        let (rw, rh, reference) = read_png(&args.dir.join(format!("{name}.png")))?;
        if args.hist {
            let mut hist = std::collections::BTreeMap::new();
            odr::histogram(&rec.ops, &mut hist);
            eprintln!("{name}: {hist:?}");
        }
        if (rw, rh) != (rec.width, rec.height) {
            return Err(format!(
                "{name}: png is {rw}x{rh}, recording is {}x{}",
                rec.width, rec.height
            ));
        }

        print!("{name}\t{}\t{go_ms:.2}", odr::count(&rec.ops));
        let mut ms = [0.0f64; BACKENDS.len()];
        for (i, (backend, run)) in BACKENDS.into_iter().enumerate() {
            let (t, out) = median_ms(&rec, run, args.iters);
            let diff = diff_fraction(&reference, &out);
            print!("\t{t:.2}\t{:.3}", diff * 100.0);
            ms[i] = t;
            totals[i] += t;
            log_ratio[i] += (t / go_ms.max(0.001)).ln();
            within[i] += usize::from(diff <= PIXEL_BUDGET);
            if let Some(limit) = args.limit {
                let over = diff * 100.0 > limit;
                match (over, allowed.contains(name)) {
                    (true, false) => over_limit.push(format!("{name} ({:.3} %)", diff * 100.0)),
                    (false, true) => stale_allow.push(name.to_string()),
                    _ => {}
                }
            }
            if let Some(dir) = &args.png_out {
                write_png(
                    &dir.join(format!("{name}.{backend}.png")),
                    rec.width,
                    rec.height,
                    &out,
                )?;
            }
        }
        println!();
        let best = (0..BACKENDS.len())
            .min_by(|&a, &b| ms[a].total_cmp(&ms[b]))
            .unwrap_or(0);
        wins[best] += 1;
        go_total += go_ms;
        pages += 1;
    }

    if pages == 0 {
        return Err("no pages matched".into());
    }
    eprintln!("\n{pages} pages. Go device time total: {go_total:.1} ms");
    for (i, (name, _)) in BACKENDS.into_iter().enumerate() {
        eprintln!(
            "{name:10} total {:8.1} ms | geomean time vs Go {:.2}x | fastest on {:3} pages | within golden tolerance on {}/{pages}",
            totals[i],
            (log_ratio[i] / pages as f64).exp(),
            wins[i],
            within[i],
        );
    }
    if let Some(limit) = args.limit {
        eprintln!(
            "limit {limit} %: {} pages above it and not in the allow file, {} allow entries that are not above it",
            over_limit.len(),
            stale_allow.len()
        );
        for name in &over_limit {
            eprintln!("  above the limit: {name}");
        }
        for name in &stale_allow {
            eprintln!("  not above the limit, remove from the allow file: {name}");
        }
        if !over_limit.is_empty() || !stale_allow.is_empty() {
            return Err("the raster pages do not agree with the allow file".into());
        }
    }
    Ok(())
}
