use crate::engine::Sheet;
use crate::model::CellRef;

fn field_needs_quotes(s: &str) -> bool {
    s.contains(';') || s.contains('"') || s.contains('\n') || s.contains('\r')
}

fn write_field(out: &mut String, s: &str) {
    if field_needs_quotes(s) {
        out.push('"');
        out.push_str(&s.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(s);
    }
}

/// Serialize raw cell contents (formulas preserved) to CSV text.
pub fn save_string(sheet: &Sheet) -> String {
    let mut out = String::new();
    if sheet.iter_cells().next().is_none() {
        return out;
    }
    for row in 0..=sheet.max_row() {
        for col in 0..=sheet.max_col() {
            if col > 0 {
                out.push(';');
            }
            write_field(&mut out, sheet.raw(&CellRef { col, row }));
        }
        out.push('\n');
    }
    out
}

/// Serialize computed display values (formulas flattened).
pub fn export_computed_string(sheet: &Sheet) -> String {
    let mut out = String::new();
    if sheet.iter_cells().next().is_none() {
        return out;
    }
    for row in 0..=sheet.max_row() {
        for col in 0..=sheet.max_col() {
            if col > 0 {
                out.push(';');
            }
            write_field(&mut out, &sheet.value(&CellRef { col, row }).display());
        }
        out.push('\n');
    }
    out
}

/// Parse CSV text back into a sheet (same rules as typing).
/// Streams byte-wise: no intermediate Vec of rows/fields, unquoted fields
/// are borrowed slices of the input (zero-copy) and only quoted fields
/// allocate. Delimiters are ASCII so byte scanning stays UTF-8 safe.
pub fn load_string(csv: &str) -> Result<Sheet, String> {
    let mut sheet = Sheet::new();
    // \r is ignored wherever it appears (previously the whole input was
    // copied once to strip it) — quoted fields skip it char by char,
    // unquoted fields borrow the slice or rebuild it without \r.
    let b = csv.as_bytes();
    let n = b.len();
    let mut i = 0usize;
    let mut row: u32 = 0;
    let mut col: u32 = 0;
    let mut field = String::new();

    while i < n {
        let f: &str;
        // scratch for the rare unquoted field containing a mid-field \r
        let owned;
        if b[i] == b'"' {
            // quoted field: unescape "" -> " into `field`
            i += 1;
            field.clear();
            loop {
                match b.get(i) {
                    None => break,
                    Some(b'"') => {
                        if b.get(i + 1) == Some(&b'"') {
                            field.push('"');
                            i += 2;
                        } else {
                            i += 1;
                            break;
                        }
                    }
                    Some(b'\r') => {
                        i += 1;
                    }
                    Some(_) => {
                        let s = i;
                        i += 1;
                        while i < n && (b[i] & 0xC0) == 0x80 {
                            i += 1; // skip UTF-8 continuation bytes
                        }
                        field.push_str(&csv[s..i]);
                    }
                }
            }
            f = field.as_str();
        } else {
            // unquoted: borrow the slice up to the next delimiter
            let s = i;
            while i < n && b[i] != b';' && b[i] != b'\n' {
                i += 1;
            }
            let slice = &csv[s..i];
            if slice.contains('\r') {
                owned = slice.replace('\r', "");
                f = &owned;
            } else {
                f = slice;
            }
        }

        if !f.is_empty() {
            sheet.set_raw_bulk(&CellRef { col, row }, f);
        }

        match b.get(i) {
            Some(b';') => {
                i += 1;
                col += 1;
            }
            Some(b'\n') => {
                i += 1;
                col = 0;
                row += 1;
            }
            _ => break,
        }
    }

    sheet.finish_bulk();
    Ok(sheet)
}

pub fn save_file(sheet: &Sheet, path: &std::path::Path) -> std::io::Result<()> {
    std::fs::write(path, save_string(sheet))
}

pub fn export_computed_file(sheet: &Sheet, path: &std::path::Path) -> std::io::Result<()> {
    std::fs::write(path, export_computed_string(sheet))
}

pub fn load_file(path: &std::path::Path) -> Result<Sheet, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    load_string(&text)
}
