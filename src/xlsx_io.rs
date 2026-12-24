//! XLSX persistence via rust_xlsxwriter (write) + direct zip/XML (read).
//!
//! Save preserves formulas (our `;` arg separator is converted to Excel's
//! `,`), cached values, and cell styles. Load restores formulas — incl.
//! shared formulas via ref-shifting — and styles from the raw XML.

use crate::engine::{Sheet, literal_value};
use crate::model::{BorderEdge, BorderSet, BorderWeight, CellRef, HAlign, NumFmt, Style, Value};
use std::path::Path;

fn xlsx_format(style: &Style) -> rust_xlsxwriter::Format {
    let mut f = rust_xlsxwriter::Format::new();
    if style.bold {
        f = f.set_bold();
    }
    if style.italic {
        f = f.set_italic();
    }
    if let Some(pt) = style.font_size {
        f = f.set_font_size(pt as f64);
    }
    if let Some(name) = style.font.and_then(crate::model::font_name) {
        f = f.set_font_name(&name);
    }
    if let Some([r, g, b]) = style.text_color {
        f = f.set_font_color(rust_xlsxwriter::Color::RGB(
            ((r as u32) << 16) | ((g as u32) << 8) | b as u32,
        ));
    }
    if let Some([r, g, b]) = style.fill_color {
        f = f.set_background_color(rust_xlsxwriter::Color::RGB(
            ((r as u32) << 16) | ((g as u32) << 8) | b as u32,
        ));
    }
    if let Some(a) = style.align {
        f = f.set_align(match a {
            HAlign::Left => rust_xlsxwriter::FormatAlign::Left,
            HAlign::Center => rust_xlsxwriter::FormatAlign::Center,
            HAlign::Right => rust_xlsxwriter::FormatAlign::Right,
        });
    }
    if let Some(nf) = style.num_fmt {
        f = f.set_num_format(nf.xlsx_code());
    }
    if let Some(b) = style.borders {
        let weight = |w| match w {
            BorderWeight::Thin => rust_xlsxwriter::FormatBorder::Thin,
            BorderWeight::Medium => rust_xlsxwriter::FormatBorder::Medium,
            BorderWeight::Thick => rust_xlsxwriter::FormatBorder::Thick,
        };
        let rgb = |c: [u8; 3]| {
            rust_xlsxwriter::Color::RGB(((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32)
        };
        // xlsx borders are per-side — None color falls back to black,
        // matching the painter's near-black default
        if let Some(e) = b.left {
            f = f.set_border_left(weight(e.weight));
            f = f.set_border_left_color(rgb(e.color.unwrap_or([0, 0, 0])));
        }
        if let Some(e) = b.right {
            f = f.set_border_right(weight(e.weight));
            f = f.set_border_right_color(rgb(e.color.unwrap_or([0, 0, 0])));
        }
        if let Some(e) = b.top {
            f = f.set_border_top(weight(e.weight));
            f = f.set_border_top_color(rgb(e.color.unwrap_or([0, 0, 0])));
        }
        if let Some(e) = b.bottom {
            f = f.set_border_bottom(weight(e.weight));
            f = f.set_border_bottom_color(rgb(e.color.unwrap_or([0, 0, 0])));
        }
    }
    f
}

/// Convert our `;` arg separator to Excel's `,` outside quoted strings.
fn excel_formula(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_str = false;
    for c in raw.chars() {
        match c {
            '"' => {
                in_str = !in_str;
                out.push(c);
            }
            ';' if !in_str => out.push(','),
            _ => out.push(c),
        }
    }
    out
}

/// Write every worksheet to `path` — formulas stay live, styles
/// preserved. `col_widths` are screen pixels; only non-default widths
/// are written, minus the ~5px cell padding Excel adds back to its
/// character width (loading converts `w` → `w*7 + 5` px, symmetric).
pub fn save_file(path: &Path, sheets: &[(&str, &Sheet, &[f32])]) -> Result<(), String> {
    let mut wb = rust_xlsxwriter::Workbook::new();
    for (name, sheet, col_widths) in sheets {
        let ws = wb.add_worksheet();
        ws.set_name(if name.is_empty() { "Sheet1" } else { name })
            .map_err(err)?;
        write_sheet(ws, sheet, col_widths)?;
    }
    wb.save(path).map_err(err)
}

fn write_sheet(
    ws: &mut rust_xlsxwriter::Worksheet,
    sheet: &Sheet,
    col_widths: &[f32],
) -> Result<(), String> {
    ws.set_default_row_height_pixels(crate::model::ROW_H_PX as u32);
    for (c, &px) in col_widths.iter().enumerate() {
        if (px - crate::model::COL_W_PX).abs() > 0.5 {
            ws.set_column_width_pixels(c as u16, (px - 5.0).max(1.0) as u32)
                .map_err(err)?;
        }
    }
    for (&row, &height) in sheet.row_heights() {
        ws.set_row_height(row, height as f64 * 0.75).map_err(err)?;
    }
    // line-level style records — <col style> merges into the same
    // ColOptions as widths (writer emits a single <col>); rows emit
    // s + customFormat only when the row is written, which
    // set_row_format itself guarantees
    for (&col, st) in sheet.col_styles() {
        ws.set_column_format(col as u16, &xlsx_format(st))
            .map_err(err)?;
    }
    for (&row, st) in sheet.row_styles() {
        ws.set_row_format(row, &xlsx_format(st)).map_err(err)?;
    }
    let date_fmt = rust_xlsxwriter::Format::new().set_num_format("yyyy-mm-dd");
    // merges first: merge_range writes styled blanks across the whole
    // box (matching Excel's own output), then the cell loop below
    // overwrites the anchor with its real content + format
    for (a, w, h) in sheet.iter_merges() {
        // resolved style — an anchor can inherit row/col formatting
        let fmt = sheet.style(a).map(|s| xlsx_format(&s)).unwrap_or_default();
        ws.merge_range(
            a.row,
            a.col as u16,
            a.row + h - 1,
            (a.col + w - 1) as u16,
            "",
            &fmt,
        )
        .map_err(err)?;
    }
    for (r, cell) in sheet.iter_cells() {
        let row = r.row;
        let col = r.col as u16;
        let fmt = cell.style.as_deref().map(xlsx_format);
        let raw: &str = &cell.raw;
        if raw.is_empty() {
            // styled-but-empty cell
            if let Some(f) = fmt {
                ws.write_blank(row, col, &f).map_err(err)?;
            }
            continue;
        }
        if raw.starts_with('=') {
            match ws.write_formula(row, col, excel_formula(raw).as_str()) {
                Ok(_) => {
                    if let Some(f) = fmt {
                        // re-write with format (formula first so Excel
                        // recalcs on open anyway)
                        ws.write_formula_with_format(row, col, excel_formula(raw).as_str(), &f)
                            .map_err(err)?;
                    }
                }
                Err(_) => {
                    ws.write_string(row, col, raw).map_err(err)?;
                }
            }
            continue;
        }
        match literal_value(raw) {
            Value::Number(n) => {
                if let Some(f) = fmt {
                    ws.write_number_with_format(row, col, n, &f).map_err(err)?;
                } else {
                    ws.write_number(row, col, n).map_err(err)?;
                }
            }
            Value::Bool(b) => {
                if let Some(f) = fmt {
                    ws.write_boolean_with_format(row, col, b, &f).map_err(err)?;
                } else {
                    ws.write_boolean(row, col, b).map_err(err)?;
                }
            }
            Value::Date(d) => {
                // Excel serial = days since 1899-12-30
                let serial = (d + 25569) as f64;
                let f = fmt.clone().unwrap_or_else(|| date_fmt.clone());
                ws.write_number_with_format(row, col, serial, &f)
                    .map_err(err)?;
            }
            _ => {
                if let Some(f) = fmt {
                    ws.write_string_with_format(row, col, raw, &f)
                        .map_err(err)?;
                } else {
                    ws.write_string(row, col, raw).map_err(err)?;
                }
            }
        }
    }
    Ok(())
}

/// Load every worksheet in workbook order: formulas restore from `<f>`
/// (shared formulas re-derived by ref-shifting the master), styles map
/// from styles.xml. Value types feed through `set_raw_bulk` so typing
/// semantics apply.
/// Returns (name, sheet, col-widths-px) tuples — widths in pixels
/// (Excel character units ×7 + padding), indexed by column.
pub fn load_file(path: &Path) -> Result<Vec<(String, Sheet, Vec<f32>)>, String> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).map_err(err)?).map_err(err)?;
    let mut names: Vec<String> = Vec::new();
    for i in 0..zip.len() {
        names.push(
            zip.by_index(i)
                .and_then(|f| f.name().map(|n| n.into_owned()))
                .map_err(err)?,
        );
    }
    names.sort();
    let read_part = |name: &str, zip: &mut zip::ZipArchive<std::fs::File>| -> Option<String> {
        zip.by_name(name)
            .ok()
            .and_then(|mut f| std::io::read_to_string(&mut f).ok())
    };
    // sheet order + names live in workbook.xml; r:id resolves through
    // workbook.xml.rels to the worksheet part
    let mut sheet_parts: Vec<(String, String)> = Vec::new();
    if let (Some(book), Some(rels)) = (
        read_part("xl/workbook.xml", &mut zip),
        read_part("xl/_rels/workbook.xml.rels", &mut zip),
    ) {
        let mut rmap: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        let attr = |tag: &str, name: &str| -> Option<String> {
            let key = format!("{name}=\"");
            tag.find(&key)
                .map(|i| &tag[i + key.len()..])
                .and_then(|t| t.split('"').nth(0).map(|v| v.to_string()))
        };
        for (m, _) in rels.match_indices("<Relationship ") {
            let tail = &rels[m..];
            let tag = &tail[..tail.find('>').unwrap_or(tail.len())];
            if tag.contains("worksheet") {
                if let (Some(id), Some(tgt)) = (attr(tag, "Id"), attr(tag, "Target")) {
                    let path = if tgt.starts_with('/') {
                        tgt.trim_start_matches('/').to_string()
                    } else {
                        format!("xl/{tgt}")
                    };
                    rmap.insert(id, path);
                }
            }
        }
        for (m, _) in book.match_indices("<sheet ") {
            let tail = &book[m..];
            let tag = &tail[..tail.find('>').unwrap_or(tail.len())];
            let name = quick_xml::escape::unescape(&attr(tag, "name").unwrap_or_default())
                .map(|c| c.into_owned())
                .unwrap_or_default();
            if let Some(part) = attr(tag, "r:id").and_then(|rid| rmap.get(&rid)) {
                sheet_parts.push((name, part.clone()));
            }
        }
    }
    if sheet_parts.is_empty() {
        // no workbook.xml — fall back to the first worksheet part found
        let first = names
            .iter()
            .find(|n| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml"))
            .cloned()
            .ok_or("no worksheet xml")?;
        sheet_parts.push(("Sheet1".into(), first));
    }
    let shared = read_part("xl/sharedStrings.xml", &mut zip)
        .map(|xml| parse_shared_strings(&xml))
        .unwrap_or_default();
    let (styles, date_flags) = read_part("xl/styles.xml", &mut zip)
        .map(|xml| parse_styles(&xml))
        .unwrap_or_default();
    let mut out = Vec::new();
    for (name, part) in &sheet_parts {
        let sheet_xml = read_part(part, &mut zip).ok_or("sheet part unreadable")?;
        let (sheet, col_widths) = load_sheet_part(&sheet_xml, &shared, &styles, &date_flags)?;
        out.push((name.clone(), sheet, col_widths));
    }
    Ok(out)
}

/// <row> attributes: `ht` height plus the `s`/`customFormat` style
/// pair — `s` alone only styles cells created later in Excel, so
/// without customFormat it isn't a row-level record.
fn read_row_attrs(e: &quick_xml::events::BytesStart, sheet: &mut Sheet, styles: &[Style]) {
    let mut row: Option<u32> = None;
    let mut height: Option<f32> = None;
    let mut xf: Option<usize> = None;
    let mut custom = false;
    for attr in e.attributes().flatten() {
        match attr.key.local_name().as_ref() {
            "r" => row = attr_str(&attr).parse().ok(),
            "ht" => height = attr_str(&attr).parse().ok(),
            "s" => xf = attr_str(&attr).parse().ok(),
            "customFormat" => {
                let v = attr_str(&attr);
                custom = v == "1" || v.eq_ignore_ascii_case("true");
            }
            _ => {}
        }
    }
    let Some(row) = row.and_then(|r| r.checked_sub(1)) else {
        return;
    };
    if let Some(height) = height {
        sheet.set_row_height(row, height * (4.0 / 3.0));
    }
    if custom {
        if let Some(st) = xf.and_then(|i| styles.get(i)) {
            sheet.set_row_style(row, Some(*st));
        }
    }
}

fn load_sheet_part(
    sheet_xml: &str,
    shared: &[String],
    styles: &[Style],
    date_flags: &[bool],
) -> Result<(Sheet, Vec<f32>), String> {
    // <cols><col min max width .../></cols> — Excel widths are in
    // characters of the workbook's base font; Calibri 11 ≈ 7px/char
    // plus ~5px cell padding. `min`/`max` are 1-based inclusive.
    let mut sheet = Sheet::new();
    let mut col_widths: Vec<f32> = Vec::new();
    for (m, _) in sheet_xml.match_indices("<col ") {
        let tail = &sheet_xml[m..];
        let end = tail.find('>').map(|e| &tail[..e + 1]).unwrap_or("");
        if !end.contains("/>") && !end.ends_with('>') {
            continue;
        }
        let attr = |name: &str| -> Option<f64> {
            let key = format!("{name}=\"");
            let v = end.find(&key).map(|i| &end[i + key.len()..])?;
            v.split('"').next()?.parse().ok()
        };
        if let (Some(min), Some(max)) = (attr("min"), attr("max")) {
            let px = attr("width")
                .map(|w| (w as f32 * 7.0 + 5.0).clamp(30.0, 400.0))
                .unwrap_or(crate::model::COL_W_PX);
            // <col style="n"> = a column-level default style — one
            // record per column, resolved under cells/rows at paint
            let cstyle = attr("style")
                .and_then(|si| styles.get(si as usize))
                .copied();
            for c in min as usize..=max as usize {
                if c == 0 {
                    continue;
                }
                if col_widths.len() < c {
                    col_widths.resize(c, crate::model::COL_W_PX);
                }
                col_widths[c - 1] = px;
                if let Some(st) = cstyle {
                    sheet.set_col_style(c as u32 - 1, Some(st));
                }
            }
        }
    }

    // Resolved cells apply as the parser completes them; only
    // shared-formula followers defer (their master may appear later),
    // so a huge sheet doesn't buffer a second copy of every cell.
    struct Pending {
        r: CellRef,
        raw: Option<String>,
        style: Option<usize>,
        shared_si: Option<usize>,
        /// `t` attribute boiled down: 0=plain, 1=shared-string, 2=bool
        ctype: u8,
    }
    // shared-formula followers only — everything else applies at </c>
    let mut deferred: Vec<Pending> = Vec::new();
    // <mergeCell ref="A1:C3"> rects collected during the cell scan —
    // applied after load so covered raws stash like a live merge
    let mut merges: Vec<(u32, u32, u32, u32)> = Vec::new();
    // shared-formula masters: si -> (pos, formula text)
    let mut masters: std::collections::HashMap<usize, (CellRef, String)> =
        std::collections::HashMap::new();
    // style index → set_style — shared by immediate + deferred paths
    let apply_style = |sheet: &mut Sheet, r: &CellRef, si: Option<usize>| {
        if let Some(st) = si.and_then(|i| styles.get(i)) {
            sheet.set_style(r, Some(*st));
        }
    };
    {
        let mut rdr = quick_xml::Reader::from_str(&sheet_xml);
        rdr.config_mut().trim_text(false);
        let mut buf = Vec::new();
        let mut cur: Option<Pending> = None;
        // shared by <c> Start and Empty (styled-but-empty writes <c .../>)
        let pending_attrs = |e: &quick_xml::events::BytesStart| {
            let mut p = Pending {
                r: CellRef { col: 0, row: 0 },
                raw: None,
                style: None,
                shared_si: None,
                ctype: 0,
            };
            for a in e.attributes().flatten() {
                match a.key.local_name().as_ref() {
                    "r" => {
                        if let Ok(cr) = attr_str(&a).parse::<CellRef>() {
                            p.r = cr;
                        }
                    }
                    "s" => p.style = attr_str(&a).parse().ok(),
                    "t" => {
                        p.ctype = match attr_str(&a).as_str() {
                            "s" => 1,
                            "b" => 2,
                            _ => 0,
                        }
                    }
                    _ => {}
                }
            }
            p
        };
        let mut in_f = false;
        let mut in_v = false;
        let mut in_is = false;
        let mut f_text = String::new();
        let mut f_type = String::new();
        let mut f_si: Option<usize> = None;
        let mut v_text = String::new();
        loop {
            match rdr.read_event_into(&mut buf) {
                Ok(quick_xml::events::Event::Start(e)) => match e.local_name().as_ref() {
                    "row" => read_row_attrs(&e, &mut sheet, styles),
                    "c" => {
                        cur = Some(pending_attrs(&e));
                    }
                    "f" => {
                        in_f = true;
                        f_text.clear();
                        f_type.clear();
                        f_si = None;
                        for a in e.attributes().flatten() {
                            match a.key.local_name().as_ref() {
                                "t" => f_type = attr_str(&a),
                                "si" => f_si = attr_str(&a).parse().ok(),
                                _ => {}
                            }
                        }
                    }
                    "v" => {
                        in_v = true;
                        v_text.clear();
                    }
                    "is" => {
                        in_is = true;
                        v_text.clear();
                    }
                    "t" if in_is => {}
                    _ => {}
                },
                Ok(quick_xml::events::Event::Text(e)) => {
                    let t = text_of(&e);
                    if in_f {
                        f_text.push_str(&t);
                    } else if in_v || in_is {
                        v_text.push_str(&t);
                    }
                }
                Ok(quick_xml::events::Event::GeneralRef(e)) => {
                    let t = reference_of(&e);
                    if in_f {
                        f_text.push_str(&t);
                    } else if in_v || in_is {
                        v_text.push_str(&t);
                    }
                }
                Ok(quick_xml::events::Event::End(e)) => match e.local_name().as_ref() {
                    "f" => {
                        in_f = false;
                        if let Some(p) = cur.as_mut() {
                            if f_type == "shared" {
                                match (&f_text[..], f_si) {
                                    ("", Some(si)) => p.shared_si = Some(si),
                                    (_, Some(si)) => {
                                        masters.insert(si, (p.r, our_formula(&f_text)));
                                        p.raw = Some(format!("={}", our_formula(&f_text)));
                                    }
                                    _ => {}
                                }
                            } else if !f_text.is_empty() {
                                p.raw = Some(format!("={}", our_formula(&f_text)));
                            }
                        }
                    }
                    "v" => in_v = false,
                    "is" => {
                        in_is = false;
                        if let Some(p) = cur.as_mut() {
                            if p.raw.is_none() && !v_text.is_empty() {
                                p.raw = Some(std::mem::take(&mut v_text));
                            }
                        }
                    }
                    "t" => {}
                    "c" => {
                        if let Some(mut p) = cur.take() {
                            if p.raw.is_none() && !v_text.is_empty() {
                                // typed literal or cached-only value
                                let is_date = p
                                    .style
                                    .and_then(|si| date_flags.get(si))
                                    .copied()
                                    .unwrap_or(false);
                                p.raw = Some(match p.ctype {
                                    1 => shared
                                        .get(v_text.parse::<usize>().unwrap_or(0))
                                        .cloned()
                                        .unwrap_or_default(),
                                    2 => {
                                        if v_text.trim() == "1" {
                                            "TRUE".into()
                                        } else {
                                            "FALSE".into()
                                        }
                                    }
                                    _ if is_date => {
                                        // Excel serial → our date text
                                        v_text
                                            .parse::<f64>()
                                            .map(|s| {
                                                let (y, m, d) = crate::model::civil_from_days(
                                                    s.floor() as i64 - 25569,
                                                );
                                                format!("{y:04}-{m:02}-{d:02}")
                                            })
                                            .unwrap_or_else(|_| v_text.clone())
                                    }
                                    _ => std::mem::take(&mut v_text),
                                });
                            }
                            // a shared follower's formula resolves in
                            // pass 2; everything else applies now so
                            // cell data isn't buffered a second time
                            if p.shared_si.is_some() {
                                deferred.push(p);
                            } else {
                                if let Some(raw) = &p.raw {
                                    if !raw.is_empty() {
                                        sheet.set_raw_bulk(&p.r, raw);
                                    }
                                }
                                apply_style(&mut sheet, &p.r, p.style);
                            }
                        }
                        v_text.clear();
                    }
                    _ => {}
                },
                Ok(quick_xml::events::Event::Empty(e)) => {
                    match e.local_name().as_ref() {
                        // self-closing <c r="A1" s="3"/> — write_blank
                        // output: a styled-but-empty cell, applied now
                        "c" => {
                            let p = pending_attrs(&e);
                            apply_style(&mut sheet, &p.r, p.style);
                        }
                        // self-closing <f t="shared" si="0"/> — how Excel
                        // actually writes shared-formula followers
                        "f" => {
                            if let Some(p) = cur.as_mut() {
                                let mut shared_f = false;
                                let mut si = None;
                                for a in e.attributes().flatten() {
                                    match a.key.local_name().as_ref() {
                                        "t" => shared_f = attr_str(&a) == "shared",
                                        "si" => si = attr_str(&a).parse().ok(),
                                        _ => {}
                                    }
                                }
                                if shared_f {
                                    p.shared_si = si;
                                }
                            }
                        }
                        "row" => read_row_attrs(&e, &mut sheet, styles),
                        "mergeCell" => {
                            if let Some(rect) = merge_ref_of(&e) {
                                merges.push(rect);
                            }
                        }
                        _ => {}
                    }
                }
                Ok(quick_xml::events::Event::Eof) => break,
                Err(e) => return Err(format!("sheet xml: {e}")),
                _ => {}
            }
            buf.clear();
        }
    }

    // pass 2: shared-formula followers — the master's formula shifted
    // to each follower's position wins; the file's cached <v> stays as
    // the fallback when the master can't be resolved. Style goes last
    // (set_raw_bulk inserts a fresh cell and would clear it).
    for p in deferred {
        let shifted = p
            .shared_si
            .and_then(|si| masters.get(&si))
            .and_then(|(mp, f)| {
                crate::formula::parse_formula(f).ok().map(|e| {
                    let s = e.shifted(
                        p.r.col as i64 - mp.col as i64,
                        p.r.row as i64 - mp.row as i64,
                    );
                    if s.has_shift_error() {
                        "#REF!".into()
                    } else {
                        format!("={}", s.to_source())
                    }
                })
            });
        if let Some(raw) = shifted.or(p.raw) {
            if !raw.is_empty() {
                sheet.set_raw_bulk(&p.r, &raw);
            }
        }
        apply_style(&mut sheet, &p.r, p.style);
    }
    sheet.finish_bulk();
    // merges last — covered raws found in the file stash inside the
    // merge (hidden like Excel, but unmerge restores them). Excel's
    // loader tolerates overlaps/invalid rects; we skip them too.
    for (c0, c1, r0, r1) in merges {
        let _ = sheet.merge(c0, c1, r0, r1);
    }
    Ok((sheet, col_widths))
}

/// Convert Excel's `,` arg separator back to ours — outside quoted strings.
fn our_formula(excel: &str) -> String {
    let mut out = String::with_capacity(excel.len());
    let mut in_str = false;
    for c in excel.chars() {
        match c {
            '"' => {
                in_str = !in_str;
                out.push(c);
            }
            ',' if !in_str => out.push(';'),
            _ => out.push(c),
        }
    }
    out
}

/// `<si>` entries → concatenated `<t>` text.
fn parse_shared_strings(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rdr = quick_xml::Reader::from_str(xml);
    rdr.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut in_si = false;
    let mut in_t = false;
    let mut cur = String::new();
    loop {
        match rdr.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Start(e)) => match e.local_name().as_ref() {
                "si" => {
                    in_si = true;
                    cur.clear();
                }
                "t" if in_si => in_t = true,
                _ => {}
            },
            Ok(quick_xml::events::Event::Text(e)) => {
                if in_t {
                    cur.push_str(&text_of(&e));
                }
            }
            Ok(quick_xml::events::Event::GeneralRef(e)) => {
                if in_t {
                    cur.push_str(&reference_of(&e));
                }
            }
            Ok(quick_xml::events::Event::End(e)) => match e.local_name().as_ref() {
                "t" => in_t = false,
                "si" => {
                    out.push(std::mem::take(&mut cur));
                    in_si = false;
                }
                _ => {}
            },
            Ok(quick_xml::events::Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

/// styles.xml → (Vec<Style> indexed by cell's `s=` attribute, parallel
/// is_date flags from numFmtId). Resolves fonts (bold, rgb color), fills
/// (solid fgColor), and xf alignment. theme/indexed colors fall back to
/// None (theme palette is deeper XML plumbing than it's worth).
fn parse_styles(xml: &str) -> (Vec<Style>, Vec<bool>) {
    #[derive(Default, Clone)]
    struct Font {
        bold: bool,
        italic: bool,
        rgb: Option<[u8; 3]>,
        name: Option<u8>,
        sz: Option<f32>,
    }
    #[derive(Default, Clone)]
    struct Fill {
        rgb: Option<[u8; 3]>,
    }
    let mut fonts: Vec<Font> = Vec::new();
    let mut fills: Vec<Fill> = Vec::new();
    let mut borders: Vec<BorderSet> = Vec::new();
    let mut styles: Vec<Style> = Vec::new();
    let mut date_flags: Vec<bool> = Vec::new();
    let mut numfmts: std::collections::HashMap<u32, String> = std::collections::HashMap::new();
    let mut rdr = quick_xml::Reader::from_str(xml);
    rdr.config_mut().trim_text(true);
    let mut buf = Vec::new();
    enum Sec {
        None,
        Fonts,
        Fills,
        Borders,
        Xfs,
    }
    let mut sec = Sec::None;
    let mut cur_font = Font::default();
    let mut cur_fill = Fill::default();
    let mut cur_border = BorderSet::default();
    // (side, edge under construction): a Start tag carries the style,
    // a child <color/> fills it in before End commits to cur_border
    let mut edge_side: u8 = 0;
    let mut edge_val: Option<BorderEdge> = None;
    let mut cur_style = Style::default();
    let mut font_id = 0usize;
    let mut fill_id = 0usize;
    let mut border_id = 0usize;
    let mut num_fmt_id = 0u32;
    let mut in_pattern = false;
    let rgb = |v: &str| -> Option<[u8; 3]> {
        let s = v.trim_start_matches('#');
        // AARRGGBB or RRGGBB
        let hex = if s.len() == 8 { &s[2..] } else { s };
        if hex.len() == 6 {
            Some([
                u8::from_str_radix(&hex[0..2], 16).ok()?,
                u8::from_str_radix(&hex[2..4], 16).ok()?,
                u8::from_str_radix(&hex[4..6], 16).ok()?,
            ])
        } else {
            None
        }
    };
    loop {
        match rdr.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Start(e)) => match e.local_name().as_ref() {
                "fonts" => sec = Sec::Fonts,
                "fills" => sec = Sec::Fills,
                "borders" => sec = Sec::Borders,
                "cellXfs" => sec = Sec::Xfs,
                "font" if matches!(sec, Sec::Fonts) => cur_font = Font::default(),
                "fill" if matches!(sec, Sec::Fills) => {
                    cur_fill = Fill::default();
                    in_pattern = false;
                }
                "border" if matches!(sec, Sec::Borders) => cur_border = BorderSet::default(),
                side @ ("left" | "right" | "top" | "bottom") if matches!(sec, Sec::Borders) => {
                    edge_side = match side {
                        "left" => 0,
                        "right" => 1,
                        "top" => 2,
                        _ => 3,
                    };
                    let mut style = String::new();
                    for a in e.attributes().flatten() {
                        if a.key.local_name().as_ref() == "style" {
                            style = attr_str(&a);
                        }
                    }
                    edge_val = border_edge(&style);
                }
                "xf" if matches!(sec, Sec::Xfs) => {
                    cur_style = Style::default();
                    font_id = 0;
                    fill_id = 0;
                    border_id = 0;
                    num_fmt_id = 0;
                    for a in e.attributes().flatten() {
                        match a.key.local_name().as_ref() {
                            "fontId" => font_id = attr_str(&a).parse().unwrap_or(0),
                            "fillId" => fill_id = attr_str(&a).parse().unwrap_or(0),
                            "borderId" => border_id = attr_str(&a).parse().unwrap_or(0),
                            "numFmtId" => num_fmt_id = attr_str(&a).parse().unwrap_or(0),
                            _ => {}
                        }
                    }
                }
                "b" if matches!(sec, Sec::Fonts) => cur_font.bold = true,
                "i" if matches!(sec, Sec::Fonts) => cur_font.italic = true,
                "sz" if matches!(sec, Sec::Fonts) => {
                    for a in e.attributes().flatten() {
                        if a.key.local_name().as_ref() == "val" {
                            cur_font.sz = attr_str(&a).parse().ok();
                        }
                    }
                }
                "name" if matches!(sec, Sec::Fonts) => {
                    for a in e.attributes().flatten() {
                        if a.key.local_name().as_ref() == "val" {
                            let v = attr_str(&a);
                            cur_font.name = crate::model::register_font_family(&v);
                        }
                    }
                }
                "patternFill" if matches!(sec, Sec::Fills) => in_pattern = true,
                "alignment" if matches!(sec, Sec::Xfs) => {
                    for a in e.attributes().flatten() {
                        if a.key.local_name().as_ref() == "horizontal" {
                            cur_style.align = match attr_str(&a).as_str() {
                                "left" => Some(HAlign::Left),
                                "center" => Some(HAlign::Center),
                                "right" => Some(HAlign::Right),
                                _ => None,
                            };
                        }
                    }
                }
                _ => {}
            },
            Ok(quick_xml::events::Event::Empty(e)) => match e.local_name().as_ref() {
                // self-closing <xf/> — no alignment child; resolve directly
                "xf" if matches!(sec, Sec::Xfs) => {
                    let mut st = Style::default();
                    let (mut fi, mut li, mut bi, mut nf) = (0usize, 0usize, 0usize, 0u32);
                    for a in e.attributes().flatten() {
                        match a.key.local_name().as_ref() {
                            "fontId" => fi = attr_str(&a).parse().unwrap_or(0),
                            "fillId" => li = attr_str(&a).parse().unwrap_or(0),
                            "borderId" => bi = attr_str(&a).parse().unwrap_or(0),
                            "numFmtId" => nf = attr_str(&a).parse().unwrap_or(0),
                            _ => {}
                        }
                    }
                    st.bold = fonts.get(fi).map(|f| f.bold).unwrap_or(false);
                    st.italic = fonts.get(fi).map(|f| f.italic).unwrap_or(false);
                    st.font = fonts.get(fi).and_then(|f| f.name);
                    st.font_size = fonts.get(fi).and_then(|f| f.sz);
                    st.text_color = fonts.get(fi).and_then(|f| f.rgb);
                    st.fill_color = fills.get(li).and_then(|f| f.rgb);
                    st.num_fmt = num_fmt_of(nf, &numfmts);
                    st.borders = borders.get(bi).copied().and_then(BorderSet::or_none);
                    styles.push(st);
                    date_flags.push(is_date_fmt(nf, &numfmts));
                }
                // self-closing <border/> = all sides empty — kept as a
                // distinct list entry so its index stays addressable
                "border" if matches!(sec, Sec::Borders) => borders.push(BorderSet::default()),
                side @ ("left" | "right" | "top" | "bottom") if matches!(sec, Sec::Borders) => {
                    let mut style = String::new();
                    for a in e.attributes().flatten() {
                        if a.key.local_name().as_ref() == "style" {
                            style = attr_str(&a);
                        }
                    }
                    let edge = border_edge(&style);
                    match side {
                        "left" => cur_border.left = edge,
                        "right" => cur_border.right = edge,
                        "top" => cur_border.top = edge,
                        _ => cur_border.bottom = edge,
                    }
                }
                "color" if matches!(sec, Sec::Borders) => {
                    if let Some(edge) = &mut edge_val {
                        for a in e.attributes().flatten() {
                            if a.key.local_name().as_ref() == "rgb" {
                                edge.color = rgb(&attr_str(&a));
                            }
                        }
                    }
                }
                // <numFmt/> elements are self-closing
                "numFmt" => {
                    let (mut id, mut code) = (0u32, String::new());
                    for a in e.attributes().flatten() {
                        match a.key.local_name().as_ref() {
                            "numFmtId" => id = attr_str(&a).parse().unwrap_or(0),
                            "formatCode" => code = attr_str(&a),
                            _ => {}
                        }
                    }
                    if id != 0 && !code.is_empty() {
                        numfmts.insert(id, code);
                    }
                }
                "b" if matches!(sec, Sec::Fonts) => cur_font.bold = true,
                "i" if matches!(sec, Sec::Fonts) => cur_font.italic = true,
                "sz" if matches!(sec, Sec::Fonts) => {
                    for a in e.attributes().flatten() {
                        if a.key.local_name().as_ref() == "val" {
                            cur_font.sz = attr_str(&a).parse().ok();
                        }
                    }
                }
                "name" if matches!(sec, Sec::Fonts) => {
                    for a in e.attributes().flatten() {
                        if a.key.local_name().as_ref() == "val" {
                            let v = attr_str(&a);
                            cur_font.name = crate::model::register_font_family(&v);
                        }
                    }
                }
                "color" if matches!(sec, Sec::Fonts) => {
                    for a in e.attributes().flatten() {
                        if a.key.local_name().as_ref() == "rgb" {
                            cur_font.rgb = rgb(&attr_str(&a));
                        }
                    }
                }
                "fgColor" | "bgColor" if matches!(sec, Sec::Fills) && in_pattern => {
                    // pattern fills use fgColor; plain solid may only have bg
                    for a in e.attributes().flatten() {
                        if a.key.local_name().as_ref() == "rgb" {
                            cur_fill.rgb = rgb(&attr_str(&a));
                        }
                    }
                }
                "alignment" if matches!(sec, Sec::Xfs) => {
                    for a in e.attributes().flatten() {
                        if a.key.local_name().as_ref() == "horizontal" {
                            cur_style.align = match attr_str(&a).as_str() {
                                "left" => Some(HAlign::Left),
                                "center" => Some(HAlign::Center),
                                "right" => Some(HAlign::Right),
                                _ => None,
                            };
                        }
                    }
                }
                _ => {}
            },
            Ok(quick_xml::events::Event::End(e)) => match e.local_name().as_ref() {
                "font" if matches!(sec, Sec::Fonts) => fonts.push(std::mem::take(&mut cur_font)),
                "fill" if matches!(sec, Sec::Fills) => fills.push(std::mem::take(&mut cur_fill)),
                "border" if matches!(sec, Sec::Borders) => {
                    borders.push(std::mem::take(&mut cur_border));
                }
                "left" | "right" | "top" | "bottom" if matches!(sec, Sec::Borders) => {
                    match edge_side {
                        0 => cur_border.left = edge_val,
                        1 => cur_border.right = edge_val,
                        2 => cur_border.top = edge_val,
                        _ => cur_border.bottom = edge_val,
                    }
                    edge_val = None;
                }
                "xf" if matches!(sec, Sec::Xfs) => {
                    cur_style.bold = fonts.get(font_id).map(|f| f.bold).unwrap_or(false);
                    cur_style.italic = fonts.get(font_id).map(|f| f.italic).unwrap_or(false);
                    cur_style.font = fonts.get(font_id).and_then(|f| f.name);
                    cur_style.font_size = fonts.get(font_id).and_then(|f| f.sz);
                    cur_style.text_color = fonts.get(font_id).and_then(|f| f.rgb);
                    cur_style.fill_color = fills.get(fill_id).and_then(|f| f.rgb);
                    cur_style.num_fmt = num_fmt_of(num_fmt_id, &numfmts);
                    cur_style.borders =
                        borders.get(border_id).copied().and_then(BorderSet::or_none);
                    styles.push(cur_style);
                    date_flags.push(is_date_fmt(num_fmt_id, &numfmts));
                    cur_style = Style::default();
                }
                "fonts" | "fills" | "borders" | "cellXfs" => sec = Sec::None,
                _ => {}
            },
            Ok(quick_xml::events::Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    (styles, date_flags)
}

/// XLSX border style name → our edge. Only thin/medium/thick exist —
/// the other line styles collapse to their stroke weight for display.
/// Absent/"none" styles mean the side has no edge.
fn border_edge(style: &str) -> Option<BorderEdge> {
    let weight = match style {
        "thin" | "hair" | "dashed" | "dotted" | "dashDot" | "dashDotDot" | "slantDashDot"
        | "double" => BorderWeight::Thin,
        "medium" | "mediumDashed" | "mediumDashDot" | "mediumDashDotDot" => BorderWeight::Medium,
        "thick" => BorderWeight::Thick,
        _ => return None,
    };
    Some(BorderEdge {
        weight,
        color: None,
    })
}

/// numFmtId → our NumFmt: the builtins we model (plain/grouped/currency/
/// percent and the date ids) plus custom codes recognized by shape.
fn num_fmt_of(id: u32, customs: &std::collections::HashMap<u32, String>) -> Option<NumFmt> {
    match id {
        0 => None,
        1 => Some(NumFmt::Fixed(0)),
        2 => Some(NumFmt::Fixed(2)),
        3 => Some(NumFmt::Grouped(0)),
        4 => Some(NumFmt::Grouped(2)),
        5 | 6 => Some(NumFmt::Currency(0, '$')),
        7 | 8 => Some(NumFmt::Currency(2, '$')),
        9 => Some(NumFmt::Percent(0)),
        10 => Some(NumFmt::Percent(2)),
        37 | 38 => Some(NumFmt::Grouped(0)),
        39 | 40 => Some(NumFmt::Grouped(2)),
        44 => Some(NumFmt::Currency(2, '$')),
        _ if is_date_fmt(id, customs) => Some(NumFmt::Date),
        _ => customs.get(&id).and_then(|c| parse_fmt_code(c)),
    }
}

/// Chars that mark a format code as currency when they survive quoting.
const CURR_SYMS: &[char] = &['$', '€', '£', '₴', '¥', '₽'];

/// Strip `[bracketed]` sections and keep quoted literal text (it carries
/// the currency symbol). Escapes `\x` and `_x`/`( )` padding markers
/// lose their marker, keeping the literal char.
fn clean_code(code: &str) -> String {
    let mut out = String::new();
    let mut chars = code.chars().peekable();
    let (mut in_q, mut in_b) = (false, false);
    // leading `$` inside a [bracket] is the OOXML locale marker, not
    // the symbol — [$€-2] means "euro, French", [$$-409] means "dollar"
    let mut b_marker = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => in_q = !in_q,
            '[' if !in_q => {
                in_b = true;
                b_marker = true;
            }
            ']' if !in_q => in_b = false,
            c if in_b && CURR_SYMS.contains(&c) => {
                if b_marker && c == '$' {
                    b_marker = false;
                } else {
                    out.push(c);
                }
            }
            '\\' | '_' if !in_b => {
                if let Some(l) = chars.next() {
                    out.push(l);
                }
            }
            _ if !in_b => out.push(c),
            _ => {}
        }
    }
    out
}

/// Recognize a custom formatCode's shape: % → Percent, date chars →
/// Date, `,` grouping → Grouped, a currency glyph → Currency,
/// otherwise count decimals in the first section → Fixed.
pub fn parse_fmt_code(code: &str) -> Option<NumFmt> {
    // belt & suspenders: `;` inside an unescaped `&quot;` would chop the
    // first section into shapelessness — decode even if a caller didn't
    let owned = quick_xml::escape::unescape(code)
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| code.to_string());
    let cleaned = clean_code(&owned);
    let first = cleaned.split(';').next().unwrap_or("");
    let decimals = first
        .split('.')
        .nth(1)
        .map(|t| t.chars().take_while(|c| matches!(c, '0' | '#')).count() as u8)
        .unwrap_or(0);
    let lower = first.to_lowercase();
    if first.contains('%') {
        Some(NumFmt::Percent(decimals))
    } else if lower.chars().any(|c| matches!(c, 'y' | 'd')) {
        Some(NumFmt::Date)
    } else if !first.chars().any(|c| matches!(c, '0' | '#')) {
        None
    } else if let Some(sym) = first.chars().find(|c| CURR_SYMS.contains(c)) {
        Some(NumFmt::Currency(decimals, sym))
    } else if first.contains(',') {
        Some(NumFmt::Grouped(decimals))
    } else {
        Some(NumFmt::Fixed(decimals))
    }
}

/// Built-in date ids plus custom codes mentioning date chars.
/// Quotes and [bracketed] sections are stripped first so `"[$-409]0.00"`
/// doesn't false-positive on `d` in a locale bracket.
fn is_date_fmt(id: u32, customs: &std::collections::HashMap<u32, String>) -> bool {
    if matches!(id, 14..=22 | 27..=36 | 45..=47 | 50..=58) {
        return true;
    }
    match customs.get(&id) {
        Some(code) => {
            let mut skip = false;
            let cleaned: String = code
                .to_lowercase()
                .chars()
                .filter_map(|c| match c {
                    '"' | '[' | ']' => {
                        skip = c != ']';
                        None
                    }
                    c if !skip => Some(c),
                    _ => None,
                })
                .collect();
            cleaned.chars().any(|c| matches!(c, 'y' | 'd'))
        }
        None => false,
    }
}

/// Text node: entity unescape (as_ref is already UTF-8 &str).
fn text_of(e: &quick_xml::events::BytesText) -> String {
    quick_xml::escape::unescape(e.as_ref())
        .unwrap_or_default()
        .into_owned()
}

/// Attribute text with XML entities resolved — formatCode arrives as
/// `&quot;$&quot;#,##0`, and the `;` inside the entity would slice the code
/// apart at the `first.split(';')` below if left raw.
fn attr_str(a: &quick_xml::events::attributes::Attribute) -> String {
    quick_xml::escape::unescape(a.value.as_ref())
        .unwrap_or_default()
        .into_owned()
}

/// `<mergeCell ref="A1:C3">` → (c0, c1, r0, r1) normalized, or None
/// for anything malformed — the loader skips those like Excel.
fn merge_ref_of(e: &quick_xml::events::BytesStart) -> Option<(u32, u32, u32, u32)> {
    let mut rf = String::new();
    for a in e.attributes().flatten() {
        if a.key.local_name().as_ref() == "ref" {
            rf = attr_str(&a);
        }
    }
    let (a, b) = rf.split_once(':')?;
    let (Ok(a), Ok(b)) = (a.parse::<CellRef>(), b.parse::<CellRef>()) else {
        return None;
    };
    Some((
        a.col.min(b.col),
        a.col.max(b.col),
        a.row.min(b.row),
        a.row.max(b.row),
    ))
}

fn reference_of(e: &quick_xml::events::BytesRef) -> String {
    quick_xml::escape::unescape(&format!("&{};", e.as_ref()))
        .unwrap_or_default()
        .into_owned()
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fmt_code_shapes() {
        // codes from a real workbook (styles were already attr-unescaped)
        assert_eq!(parse_fmt_code("\"$\"#,##0"), Some(NumFmt::Currency(0, '$')));
        assert_eq!(
            parse_fmt_code("\"$\"#,##0.00"),
            Some(NumFmt::Currency(2, '$'))
        );
        // locale brackets carry the symbol: [$$-409], [$€-2], [$₴-422]
        assert_eq!(
            parse_fmt_code("[$€-2]#,##0"),
            Some(NumFmt::Currency(0, '€'))
        );
        assert_eq!(
            parse_fmt_code("#,##0[$₴-422]"),
            Some(NumFmt::Currency(0, '₴'))
        );
        assert_eq!(
            parse_fmt_code("#,##0\\ \"₴\""),
            Some(NumFmt::Currency(0, '₴'))
        );
        assert_eq!(parse_fmt_code("0.000"), Some(NumFmt::Fixed(3)));
        assert_eq!(parse_fmt_code("0.0%"), Some(NumFmt::Percent(1)));
        // even if an entity sneaks through unescaped, the `;` inside
        // `&quot;` must not truncate the code into shapelessness
        assert_eq!(
            parse_fmt_code("&quot;$&quot;#,##0"),
            Some(NumFmt::Currency(0, '$'))
        );
    }
}
