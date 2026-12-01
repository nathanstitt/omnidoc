//! Measures how often `Program::parse` and the Go font library accept the
//! same damaged font. Go `TestRecordDamagedFontPrograms` records its result
//! for 150 damaged variants of 6 fixture fonts.
//!
//! The two libraries are different parsers, so full agreement is not
//! possible. The test reports the counts. It fails only if a variant makes
//! the Rust side panic (an error is the contract for malformed input).

use omnidoc_font::{Program, ProgramKind};

#[test]
fn damaged_programs() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("damaged_programs: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let path = std::path::Path::new(&dir).join("font-damaged.bin");
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut r = &file[..];
    let mut take = |n: usize| {
        let (head, tail) = r.split_at(n);
        r = tail;
        head
    };
    assert_eq!(take(6), b"OFDV1\0");
    let u32_of = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap()) as usize;

    // The generator of the Go test.
    let mut state: u64 = 20261201;
    let mut next = |n: usize| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 33) % n as u64) as usize
    };
    let (mut both, mut neither, mut go_only, mut rust_only) = (0, 0, 0, 0);
    for _ in 0..u32_of(take(4)) {
        let n = u32_of(take(4));
        let name = String::from_utf8_lossy(take(n)).into_owned();
        let kind = match take(1)[0] {
            0 => ProgramKind::TrueType,
            1 => ProgramKind::Cff,
            _ => ProgramKind::Type1,
        };
        let n = u32_of(take(4));
        let base = take(n).to_vec();
        let (mut f_go, mut f_rust) = (0, 0);
        for i in 0..u32_of(take(4)) {
            let mut data = base.clone();
            let mut at = next(data.len());
            if i % 3 == 0 {
                at = next(data.len().min(512));
            }
            match i % 5 {
                0 => data.truncate(at),
                1 | 2 => data[at] ^= 1 << next(8),
                _ => {
                    for k in 0..4 {
                        if at + k < data.len() {
                            data[at + k] = next(256) as u8;
                        }
                    }
                }
            }
            let go = take(1)[0] != 0;
            // Parse, and read each glyph: a font that parses must not panic
            // later.
            let rust = Program::parse(&data, kind).map(|p| {
                for gid in 0..p.num_glyphs().min(3000) {
                    let _ = (p.outline(gid), p.advance_em(gid), p.glyph_name(gid));
                }
                let _ = (p.metrics(), p.v_metrics(), p.gid_for_rune(0x41));
            });
            f_go += usize::from(go);
            f_rust += usize::from(rust.is_ok());
            match (go, rust.is_ok()) {
                (true, true) => both += 1,
                (false, false) => neither += 1,
                (true, false) => go_only += 1,
                (false, true) => rust_only += 1,
            }
        }
        eprintln!("damaged_programs: {name}: go parses {f_go}, rust parses {f_rust}");
    }
    eprintln!(
        "damaged_programs: both parse {both}, neither {neither}, only Go {go_only}, only Rust {rust_only}"
    );
}
