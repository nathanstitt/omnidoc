#![no_main]

use libfuzzer_sys::fuzz_target;

// Byte 0 picks the model that goes back in; the rest is the package. An even
// byte gives the editor's own read model, so `save` renders each part twice
// and keeps it. An odd byte gives the model of `Document::open_bytes`, which
// keeps no unknown XML, so the parts change and `save` writes them, rewrites
// the content types of a removed part and logs what each part loses.
fuzz_target!(|data: &[u8]| {
    let Some((&selector, package)) = data.split_first() else {
        return;
    };
    let Ok(mut editor) = omnidoc_docx::Editor::open(package) else {
        return;
    };
    let model = if selector % 2 == 0 {
        editor.document().clone()
    } else {
        let Ok(document) = omnidoc_docx::Document::open_bytes(package) else {
            return;
        };
        document
    };
    editor.set_document(model);
    let _ = editor.save();
});
