#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = omnidoc_xlsx::Workbook::open_bytes(data);
});
