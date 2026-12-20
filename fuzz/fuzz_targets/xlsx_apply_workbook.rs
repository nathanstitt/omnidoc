#![no_main]

use libfuzzer_sys::fuzz_target;

// A host patches a source file with the model that the reader gave of it.
fuzz_target!(|data: &[u8]| {
    let Ok(workbook) = omnidoc_xlsx::Workbook::open_bytes(data) else {
        return;
    };
    let Ok(mut file) = omnidoc_xlsx::File::edit(data.to_vec()) else {
        return;
    };
    if file.apply_workbook(&workbook).is_ok() {
        let _ = file.save();
    }
});
