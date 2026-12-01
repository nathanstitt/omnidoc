//! Differential test of `load_data_url` against Go (parity unit 3). Go
//! `pkg/resource/portcases_test.go` records `LoadDataURL` on 373 URLs. The
//! recording is committed.

use omnidoc_resource::load_data_url;

#[test]
fn differential() {
    let mut data: &[u8] = include_bytes!("data/dataurl-cases.bin");
    let mut take = |n: usize| {
        let (head, tail) = data.split_at(n);
        data = tail;
        head
    };
    assert_eq!(take(6), b"ODUV1\0");
    let len = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap()) as usize;
    let cases = len(take(4));
    let (mut decoded, mut differences) = (0, Vec::new());
    for _ in 0..cases {
        let n = len(take(4));
        let url = take(n).to_vec();
        let ok = take(1)[0] != 0;
        let n = len(take(4));
        let go_data = take(n).to_vec();
        let n = len(take(4));
        let go_type = String::from_utf8_lossy(take(n)).into_owned();
        let Ok(url) = String::from_utf8(url) else {
            continue;
        };
        decoded += usize::from(ok);
        match load_data_url(&url) {
            Ok(r) if ok && r.data == go_data && r.content_type == go_type => {}
            Err(_) if !ok => {}
            rust => differences.push(format!(
                "{url:?}: go {ok} {:?} {go_type:?}, rust {rust:?}",
                String::from_utf8_lossy(&go_data)
            )),
        }
    }
    assert!(data.is_empty());
    eprintln!(
        "data URL differential: {cases} URLs ({decoded} decode in Go), {} differences",
        differences.len()
    );
    for d in differences.iter().take(20) {
        eprintln!("  {d:.300}");
    }
    assert!(differences.is_empty());
}
