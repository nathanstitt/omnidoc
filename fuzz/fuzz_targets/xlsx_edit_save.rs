#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(file) = omnidoc_xlsx::File::edit(data.to_vec()) {
        let _ = file.save();
    }
});
