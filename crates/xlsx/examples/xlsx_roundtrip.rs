//! Native driver for oracles/office.oracle.test.mjs.
use omnidoc_xlsx::{File, Value, Workbook};
use std::error::Error;
use std::io::{self, Read};

fn main() -> Result<(), Box<dyn Error>> {
    let mut text = String::new();
    io::stdin().read_to_string(&mut text)?;
    let mut file = File::new();
    file.sheet("Sheet1")?.set_string(1, 1, &text)?;
    let book = Workbook::open_bytes(&file.save()?)?;
    let cell = book
        .sheets
        .first()
        .and_then(|s| s.cells.first())
        .and_then(|row| row.first())
        .ok_or("missing A1")?;
    let Value::String(text) = &cell.value else {
        return Err("A1 did not reopen as a string".into());
    };
    print!("{text}");
    Ok(())
}
