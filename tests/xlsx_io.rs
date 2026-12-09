use rustsheet::engine::Sheet;
use rustsheet::model::{CellRef, HAlign, NumFmt, Style};
use rustsheet::xlsx_io;
use std::io::{Cursor, Read, Write};
use zip::write::SimpleFileOptions;

fn r(s: &str) -> CellRef {
    s.parse().unwrap()
}

#[test]
fn xlsx_round_trip() {
    let mut sheet = Sheet::new();
    sheet.set_raw(&r("A1"), "10");
    sheet.set_raw(&r("A2"), "=A1*2");
    sheet.set_raw(&r("B1"), "hello");
    sheet.set_raw(&r("B2"), "TRUE");
    sheet.set_style(
        &r("B1"),
        Some(Style {
            bold: true,
            italic: true,
            font: Some(0), // Consolas
            font_size: Some(14.0),
            text_color: Some([255, 0, 0]),
            fill_color: Some([255, 255, 0]),
            align: Some(HAlign::Center),
            num_fmt: None,
        }),
    );
    // number formats
    sheet.set_raw(&r("C1"), "0.125");
    sheet.set_style(
        &r("C1"),
        Some(Style {
            num_fmt: Some(NumFmt::Percent(1)),
            ..Default::default()
        }),
    );
    sheet.set_raw(&r("C2"), "123.5");
    sheet.set_style(
        &r("C2"),
        Some(Style {
            num_fmt: Some(NumFmt::Fixed(2)),
            ..Default::default()
        }),
    );
    // styled-but-empty cell must keep its fill through save/load
    sheet.set_style(
        &r("D3"),
        Some(Style {
            fill_color: Some([0, 200, 0]),
            ..Default::default()
        }),
    );

    let path = std::env::temp_dir().join("rustsheet_roundtrip.xlsx");
    let widths: Vec<f32> = vec![120.0, 60.0];
    xlsx_io::save_file(&path, &[("First", &sheet, widths.as_slice())]).unwrap();
    let book = xlsx_io::load_file(&path).unwrap();
    std::fs::remove_file(&path).ok();

    assert_eq!(book.len(), 1);
    assert_eq!(book[0].0, "First");
    let (loaded, loaded_widths) = (&book[0].1, &book[0].2);

    // column widths survive the round trip (±1px of the px→char→px math)
    assert!((loaded_widths[0] - 120.0).abs() <= 1.0);
    assert!((loaded_widths[1] - 60.0).abs() <= 1.0);

    assert_eq!(loaded.raw(&r("A1")), "10");
    assert_eq!(loaded.raw(&r("B1")), "hello");
    // formula restores as raw source (not its cached value)
    assert_eq!(loaded.raw(&r("A2")), "=A1*2");
    assert_eq!(loaded.value(&r("A2")).display(), "20");
    // style survives
    let st = loaded.style(&r("B1")).expect("B1 style lost");
    assert!(st.bold);
    assert!(st.italic);
    assert_eq!(st.font, Some(0));
    assert_eq!(st.text_color, Some([255, 0, 0]));
    assert_eq!(st.fill_color, Some([255, 255, 0]));
    assert_eq!(st.align, Some(HAlign::Center));
    // number formats survive
    assert_eq!(
        loaded.style(&r("C1")).and_then(|s| s.num_fmt),
        Some(NumFmt::Percent(1))
    );
    assert_eq!(
        loaded.style(&r("C2")).and_then(|s| s.num_fmt),
        Some(NumFmt::Fixed(2))
    );
    assert_eq!(
        loaded.value(&r("C1")).display_fmt(loaded.style(&r("C1"))),
        "12.5%"
    );
    assert_eq!(
        loaded.value(&r("C2")).display_fmt(loaded.style(&r("C2"))),
        "123.50"
    );
    // styled-but-empty keeps its fill
    assert_eq!(
        loaded.style(&r("D3")).and_then(|s| s.fill_color),
        Some([0, 200, 0])
    );
}

#[test]
fn xlsx_dates_come_back_as_dates() {
    // rust_xlsxwriter writes our Date values with a yyyy-mm-dd numFmt —
    // on reload the cell must parse back to a date, not a serial number.
    let mut sheet = Sheet::new();
    sheet.set_raw(&r("A1"), "2026-12-04");
    assert_eq!(sheet.value(&r("A1")).display(), "2026-12-04");

    let path = std::env::temp_dir().join("rustsheet_dates.xlsx");
    xlsx_io::save_file(&path, &[("S", &sheet, &[])]).unwrap();
    let book = xlsx_io::load_file(&path).unwrap();
    std::fs::remove_file(&path).ok();
    let loaded = &book[0].1;

    assert_eq!(loaded.value(&r("A1")).display(), "2026-12-04");
}

#[test]
fn xlsx_multi_sheet_round_trip() {
    // every worksheet keeps its cells and its own column widths
    let mut a = Sheet::new();
    a.set_raw(&r("A1"), "10");
    let mut b = Sheet::new();
    b.set_raw(&r("B2"), "hello");

    let (wa, wb) = (vec![150.0], vec![80.0]);
    let path = std::env::temp_dir().join("rustsheet_multi.xlsx");
    xlsx_io::save_file(
        &path,
        &[("Alpha", &a, wa.as_slice()), ("Beta", &b, wb.as_slice())],
    )
    .unwrap();
    let book = xlsx_io::load_file(&path).unwrap();
    std::fs::remove_file(&path).ok();

    assert_eq!(book.len(), 2);
    assert_eq!(book[0].0, "Alpha");
    assert_eq!(book[1].0, "Beta");
    assert_eq!(book[0].1.raw(&r("A1")), "10");
    assert_eq!(book[1].1.raw(&r("B2")), "hello");
    assert!((book[0].2[0] - 150.0).abs() <= 1.0);
    assert!((book[1].2[0] - 80.0).abs() <= 1.0);
}

#[test]
fn google_sheets_formula_quotes_round_trip() {
    let formula = r#"=IF(A2<>"";TEXT(A2;"yyyy-mm");"")"#;
    let mut sheet = Sheet::new();
    sheet.set_raw(&r("A2"), "2024-01-15");
    sheet.set_raw(&r("B2"), formula);
    sheet.set_raw(&r("B3"), r#"=IF(A3<>"";TEXT(A3;"yyyy-mm");"")"#);
    assert_eq!(sheet.raw(&r("B2")), formula);
    let path =
        std::env::temp_dir().join(format!("rustsheet_gs_quotes_{}.xlsx", std::process::id()));
    xlsx_io::save_file(&path, &[("S", &sheet, &[])]).unwrap();
    let book = xlsx_io::load_file(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    let loaded = &book[0].1;
    assert_eq!(loaded.raw(&r("B2")), formula);
    assert_eq!(loaded.raw(&r("B3")), sheet.raw(&r("B3")));
    assert_eq!(loaded.value(&r("B2")).display(), "2024-01");
    assert_eq!(loaded.value(&r("B3")).display(), "");
}

#[test]
fn google_sheets_entity_encoded_formula_load() {
    let mut sheet = Sheet::new();
    let formula = r#"=IF(A2<>"";TEXT(A2;"yyyy-mm");"")"#;
    let literal_formula = r#"=IF(1<2;"a & b";"")"#;
    sheet.set_raw(&r("A2"), "2024-01-15");
    sheet.set_raw(&r("B2"), formula);
    sheet.set_raw(&r("B3"), literal_formula);
    sheet.set_raw(&r("C1"), "a & \"quoted\" b");
    let path =
        std::env::temp_dir().join(format!("rustsheet_gs_entities_{}.xlsx", std::process::id()));
    xlsx_io::save_file(&path, &[("S", &sheet, &[])]).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(std::fs::read(&path).unwrap())).unwrap();
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if entry.name().unwrap() == "xl/worksheets/sheet1.xml" {
            let xml = String::from_utf8(data).unwrap();
            let mut encoded = String::new();
            let mut rest = xml.as_str();
            let mut count = 0;
            while let Some(start) = rest.find("<f>") {
                encoded.push_str(&rest[..start + 3]);
                rest = &rest[start + 3..];
                let end = rest.find("</f>").unwrap();
                let quote = if count == 0 { "&quot;" } else { "&#34;" };
                encoded.push_str(
                    &rest[..end]
                        .replace('"', quote)
                        .replace("&lt;", "&#60;")
                        .replace("&gt;", "&#x3E;"),
                );
                rest = &rest[end..];
                count += 1;
            }
            assert_eq!(count, 2);
            encoded.push_str(rest);
            data = encoded.into_bytes();
        }
        writer
            .start_file(entry.name().unwrap(), SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&data).unwrap();
    }
    std::fs::write(&path, writer.finish().unwrap().into_inner()).unwrap();
    let book = xlsx_io::load_file(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    let loaded = &book[0].1;
    assert_eq!(loaded.raw(&r("B2")), formula);
    assert_eq!(loaded.value(&r("B2")).display(), "2024-01");
    assert_eq!(loaded.raw(&r("B3")), literal_formula);
    assert_eq!(loaded.value(&r("B3")).display(), "a & b");
    assert_eq!(loaded.raw(&r("C1")), "a & \"quoted\" b");
}
