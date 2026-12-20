#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(doc) = omnidoc_docx::Document::open_bytes(data) {
        let _ = doc.to_bytes();
    }
});
