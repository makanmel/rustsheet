//! XLSX persistence via rust_xlsxwriter (write) + direct zip/XML (read).
//!
//! Save preserves formulas (our `;` arg separator is converted to Excel's
//! `,`), cached values, and cell styles. Load restores formulas — incl.
//! shared formulas via ref-shifting — and styles from the raw XML.

use crate::engine::{Sheet, literal_value};
use crate::model::{CellRef, HAlign, NumFmt, Style, Value};
use std::path::Path;

fn xlsx_format(style: &Style) -> rust_xlsxwriter::Format {
    let mut f = rust_xlsxwriter::Format::new();
    if style.bold {
        f = f.set_bold();
    }
    if style.italic {
        f = f.set_italic();
    }
    if let Some(i) = style.font {
        if let Some((name, ..)) = crate::model::FONTS.get(i as usize) {
            f = f.set_font_name(*name);
        }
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

/// Write the sheet to `path` — formulas stay live, styles preserved.
pub fn save_file(sheet: &Sheet, path: &Path) -> Result<(), String> {
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    let date_fmt = rust_xlsxwriter::Format::new().set_num_format("yyyy-mm-dd");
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
    wb.save(path).map_err(err)
}

/// Load the first worksheet: formulas restore from `<f>` (shared formulas
/// re-derived by ref-shifting the master), styles map from styles.xml.
/// Value types feed through `set_raw_bulk` so typing semantics apply.
pub fn load_file(path: &Path) -> Result<Sheet, String> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).map_err(err)?).map_err(err)?;
    // first sheet xml in zip order (sheet1.xml in practice)
    let mut names: Vec<String> = Vec::new();
    for i in 0..zip.len() {
        names.push(
            zip.by_index(i)
                .and_then(|f| f.name().map(|n| n.into_owned()))
                .map_err(err)?,
        );
    }
    names.sort();
    let sheet_name = names
        .iter()
        .find(|n| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml"))
        .cloned()
        .ok_or("no worksheet xml")?;
    let read_part = |name: &str, zip: &mut zip::ZipArchive<std::fs::File>| -> Option<String> {
        zip.by_name(name)
            .ok()
            .and_then(|mut f| std::io::read_to_string(&mut f).ok())
    };
    let shared = read_part("xl/sharedStrings.xml", &mut zip)
        .map(|xml| parse_shared_strings(&xml))
        .unwrap_or_default();
    let (styles, date_flags) = read_part("xl/styles.xml", &mut zip)
        .map(|xml| parse_styles(&xml))
        .unwrap_or_default();
    let sheet_xml = read_part(&sheet_name, &mut zip).ok_or("sheet part unreadable")?;

    // pass 1: collect cells; shared-formula followers resolved in pass 2
    struct Pending {
        r: CellRef,
        raw: Option<String>,
        style: Option<usize>,
        shared_si: Option<usize>,
        ctype: String,
    }
    let mut pending: Vec<Pending> = Vec::new();
    // shared-formula masters: si -> (pos, formula text)
    let mut masters: std::collections::HashMap<usize, (CellRef, String)> =
        std::collections::HashMap::new();
    {
        let mut rdr = quick_xml::Reader::from_str(&sheet_xml);
        rdr.config_mut().trim_text(true);
        let mut buf = Vec::new();
        let mut cur: Option<Pending> = None;
        // shared by <c> Start and Empty (styled-but-empty writes <c .../>)
        let pending_attrs = |e: &quick_xml::events::BytesStart| {
            let mut p = Pending {
                r: CellRef { col: 0, row: 0 },
                raw: None,
                style: None,
                shared_si: None,
                ctype: String::new(),
            };
            for a in e.attributes().flatten() {
                match a.key.local_name().as_ref() {
                    "r" => {
                        if let Ok(cr) = attr_str(&a).parse::<CellRef>() {
                            p.r = cr;
                        }
                    }
                    "s" => p.style = attr_str(&a).parse().ok(),
                    "t" => p.ctype = attr_str(&a),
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
                                p.raw = Some(v_text.clone());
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
                                p.raw = Some(match p.ctype.as_str() {
                                    "s" => shared
                                        .get(v_text.parse::<usize>().unwrap_or(0))
                                        .cloned()
                                        .unwrap_or_default(),
                                    "b" => {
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
                                    _ => v_text.clone(),
                                });
                            }
                            pending.push(p);
                        }
                        v_text.clear();
                    }
                    _ => {}
                },
                Ok(quick_xml::events::Event::Empty(e)) => {
                    // self-closing <c r="A1" s="3"/> — write_blank output:
                    // a styled-but-empty cell, no children to wait for
                    if e.local_name().as_ref() == "c" {
                        pending.push(pending_attrs(&e));
                    }
                }
                Ok(quick_xml::events::Event::Eof) => break,
                Err(e) => return Err(format!("sheet xml: {e}")),
                _ => {}
            }
            buf.clear();
        }
    }

    let mut sheet = Sheet::new();
    for p in pending {
        let raw = match p.raw {
            Some(r) if !r.is_empty() => Some(r),
            _ => match p.shared_si {
                // follower of a shared formula: shift the master to here
                Some(si) => masters.get(&si).and_then(|(mp, f)| {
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
                }),
                None => None,
            },
        };
        if let Some(raw) = raw {
            sheet.set_raw_bulk(&p.r, &raw);
        }
        if let Some(si) = p.style {
            if let Some(st) = styles.get(si) {
                sheet.set_style(&p.r, Some(*st));
            }
        }
    }
    sheet.finish_bulk();
    Ok(sheet)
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
    rdr.config_mut().trim_text(true);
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
    }
    #[derive(Default, Clone)]
    struct Fill {
        rgb: Option<[u8; 3]>,
    }
    let mut fonts: Vec<Font> = Vec::new();
    let mut fills: Vec<Fill> = Vec::new();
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
        Xfs,
    }
    let mut sec = Sec::None;
    let mut cur_font = Font::default();
    let mut cur_fill = Fill::default();
    let mut cur_style = Style::default();
    let mut font_id = 0usize;
    let mut fill_id = 0usize;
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
                "cellXfs" => sec = Sec::Xfs,
                "font" if matches!(sec, Sec::Fonts) => cur_font = Font::default(),
                "fill" if matches!(sec, Sec::Fills) => {
                    cur_fill = Fill::default();
                    in_pattern = false;
                }
                "xf" if matches!(sec, Sec::Xfs) => {
                    cur_style = Style::default();
                    font_id = 0;
                    fill_id = 0;
                    num_fmt_id = 0;
                    for a in e.attributes().flatten() {
                        match a.key.local_name().as_ref() {
                            "fontId" => font_id = attr_str(&a).parse().unwrap_or(0),
                            "fillId" => fill_id = attr_str(&a).parse().unwrap_or(0),
                            "numFmtId" => num_fmt_id = attr_str(&a).parse().unwrap_or(0),
                            _ => {}
                        }
                    }
                }
                "b" if matches!(sec, Sec::Fonts) => cur_font.bold = true,
                "i" if matches!(sec, Sec::Fonts) => cur_font.italic = true,
                "name" if matches!(sec, Sec::Fonts) => {
                    for a in e.attributes().flatten() {
                        if a.key.local_name().as_ref() == "val" {
                            let v = attr_str(&a);
                            cur_font.name = crate::model::FONTS
                                .iter()
                                .position(|f| f.0 == v)
                                .map(|i| i as u8);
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
                    let (mut fi, mut li, mut nf) = (0usize, 0usize, 0u32);
                    for a in e.attributes().flatten() {
                        match a.key.local_name().as_ref() {
                            "fontId" => fi = attr_str(&a).parse().unwrap_or(0),
                            "fillId" => li = attr_str(&a).parse().unwrap_or(0),
                            "numFmtId" => nf = attr_str(&a).parse().unwrap_or(0),
                            _ => {}
                        }
                    }
                    st.bold = fonts.get(fi).map(|f| f.bold).unwrap_or(false);
                    st.italic = fonts.get(fi).map(|f| f.italic).unwrap_or(false);
                    st.font = fonts.get(fi).and_then(|f| f.name);
                    st.text_color = fonts.get(fi).and_then(|f| f.rgb);
                    st.fill_color = fills.get(li).and_then(|f| f.rgb);
                    st.num_fmt = num_fmt_of(nf, &numfmts);
                    styles.push(st);
                    date_flags.push(is_date_fmt(nf, &numfmts));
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
                "name" if matches!(sec, Sec::Fonts) => {
                    for a in e.attributes().flatten() {
                        if a.key.local_name().as_ref() == "val" {
                            let v = attr_str(&a);
                            cur_font.name = crate::model::FONTS
                                .iter()
                                .position(|f| f.0 == v)
                                .map(|i| i as u8);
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
                "xf" if matches!(sec, Sec::Xfs) => {
                    cur_style.bold = fonts.get(font_id).map(|f| f.bold).unwrap_or(false);
                    cur_style.italic = fonts.get(font_id).map(|f| f.italic).unwrap_or(false);
                    cur_style.font = fonts.get(font_id).and_then(|f| f.name);
                    cur_style.text_color = fonts.get(font_id).and_then(|f| f.rgb);
                    cur_style.fill_color = fills.get(fill_id).and_then(|f| f.rgb);
                    cur_style.num_fmt = num_fmt_of(num_fmt_id, &numfmts);
                    styles.push(cur_style);
                    date_flags.push(is_date_fmt(num_fmt_id, &numfmts));
                    cur_style = Style::default();
                }
                "fonts" | "fills" | "cellXfs" => sec = Sec::None,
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

/// numFmtId → our NumFmt: the builtins we model (0/0.00/0%/0.00% and
/// the date ids) plus custom codes recognized by shape.
fn num_fmt_of(id: u32, customs: &std::collections::HashMap<u32, String>) -> Option<NumFmt> {
    match id {
        0 => None,
        1 => Some(NumFmt::Fixed(0)),
        2 => Some(NumFmt::Fixed(2)),
        9 => Some(NumFmt::Percent(0)),
        10 => Some(NumFmt::Percent(2)),
        _ if is_date_fmt(id, customs) => Some(NumFmt::Date),
        _ => customs.get(&id).and_then(|c| parse_fmt_code(c)),
    }
}

/// Recognize a custom formatCode's shape: % → Percent, date chars →
/// Date, otherwise count decimals in the first section → Fixed.
/// Quotes and [bracketed] sections are stripped like `is_date_fmt`.
fn parse_fmt_code(code: &str) -> Option<NumFmt> {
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
    let first = cleaned.split(';').next().unwrap_or("");
    let decimals = first
        .split('.')
        .nth(1)
        .map(|t| t.chars().take_while(|c| matches!(c, '0' | '#')).count() as u8)
        .unwrap_or(0);
    if first.contains('%') {
        Some(NumFmt::Percent(decimals))
    } else if first.chars().any(|c| matches!(c, 'y' | 'd')) {
        Some(NumFmt::Date)
    } else if first.chars().any(|c| matches!(c, '0' | '#')) {
        Some(NumFmt::Fixed(decimals))
    } else {
        None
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

fn attr_str(a: &quick_xml::events::attributes::Attribute) -> String {
    a.value.to_string()
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
