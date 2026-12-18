#![no_main]

use libfuzzer_sys::fuzz_target;
use omnidoc::Format;

fuzz_target!(|data: &[u8]| {
    omnidoc_fuzz::open_and_write(Format::Markdown, Format::Markdown, data);
});
