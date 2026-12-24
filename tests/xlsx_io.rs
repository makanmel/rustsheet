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
            borders: None,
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
    let st = loaded.cell_style(&r("B1")).expect("B1 style lost");
    assert!(st.bold);
    assert!(st.italic);
    assert_eq!(st.font, Some(0));
    assert_eq!(st.text_color, Some([255, 0, 0]));
    assert_eq!(st.fill_color, Some([255, 255, 0]));
    assert_eq!(st.align, Some(HAlign::Center));
    // number formats survive
    assert_eq!(
        loaded.cell_style(&r("C1")).and_then(|s| s.num_fmt),
        Some(NumFmt::Percent(1))
    );
    assert_eq!(
        loaded.cell_style(&r("C2")).and_then(|s| s.num_fmt),
        Some(NumFmt::Fixed(2))
    );
    assert_eq!(
        loaded
            .value(&r("C1"))
            .display_fmt(loaded.cell_style(&r("C1"))),
        "12.5%"
    );
    assert_eq!(
        loaded
            .value(&r("C2"))
            .display_fmt(loaded.cell_style(&r("C2"))),
        "123.50"
    );
    // styled-but-empty keeps its fill
    assert_eq!(
        loaded.cell_style(&r("D3")).and_then(|s| s.fill_color),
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

#[test]
fn google_sheets_dummy_wrapper_with_escaped_quotes_round_trip() {
    let formula = r###"=IFERROR(__xludf.DUMMYFUNCTION("IF(B2<>"""", VLOOKUP(B2, QUERY('Поставка'!$A:$D,""SELECT B, MAX(A), MAX(D) WHERE A <= date '"" & TEXT(A2, ""yyyy-mm-dd"") & ""' GROUP BY B""), 3, FALSE), """")");1380.0)"###;
    let mut sheet = Sheet::new();
    sheet.set_raw(&r("A1"), formula);
    assert_eq!(sheet.value(&r("A1")).display(), "1380");
    let expr = rustsheet::formula::parse_formula(&formula[1..]).unwrap();
    assert_eq!(
        rustsheet::formula::parse_formula(&expr.to_source()).unwrap(),
        expr
    );
    let path = std::env::temp_dir().join(format!(
        "rustsheet_escaped_dummy_{}.xlsx",
        std::process::id()
    ));
    xlsx_io::save_file(&path, &[("S", &sheet, &[])]).unwrap();
    let book = xlsx_io::load_file(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    let loaded = &book[0].1;
    assert_eq!(loaded.raw(&r("A1")), formula);
    assert_eq!(loaded.value(&r("A1")).display(), "1380");
}

#[test]
fn match_arrayformula_and_whole_column_refs_round_trip() {
    let formula = "=IFERROR(MATCH(L123;$A:$A;0);MATCH(TRUE;ARRAYFORMULA(ISBLANK(A1:A10511));0))";
    let mut sheet = Sheet::new();
    sheet.set_raw(&r("A1"), "header");
    sheet.set_raw(&r("A2"), "found");
    sheet.set_raw(&r("L123"), "missing");
    sheet.set_raw(&r("M123"), formula);
    assert_eq!(sheet.value(&r("M123")).display(), "3");
    let path =
        std::env::temp_dir().join(format!("rustsheet_match_array_{}.xlsx", std::process::id()));
    xlsx_io::save_file(&path, &[("S", &sheet, &[])]).unwrap();
    let mut book = xlsx_io::load_file(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    let loaded = &mut book[0].1;
    assert_eq!(loaded.raw(&r("M123")), formula);
    assert_eq!(loaded.value(&r("M123")).display(), "3");
    loaded.set_raw(&r("L123"), "found");
    assert_eq!(loaded.value(&r("M123")).display(), "2");
}

#[test]
fn xlsx_row_heights_round_trip_points_custom_flags_and_empty_rows() {
    let mut first = Sheet::new();
    first.set_raw(&r("A1"), "10");
    first.set_row_height(0, 72.5);
    first.set_row_height(4999, 48.0);
    let mut second = Sheet::new();
    second.set_row_height(2, 19.0);
    let path =
        std::env::temp_dir().join(format!("rustsheet_row_heights_{}.xlsx", std::process::id()));
    xlsx_io::save_file(&path, &[("First", &first, &[]), ("Second", &second, &[])]).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(std::fs::read(&path).unwrap())).unwrap();
    let mut xml = String::new();
    archive
        .by_name("xl/worksheets/sheet1.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    assert!(xml.contains("customHeight=\"1\""));
    assert!(xml.contains("ht=\"54.75\""), "{xml}");
    assert!(xml.contains("ht=\"36\""), "{xml}");
    let book = xlsx_io::load_file(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert!((book[0].1.row_height(0) - 72.5).abs() <= 0.5);
    assert!((book[0].1.row_height(4999) - 48.0).abs() < 0.001);
    assert!((book[1].1.row_height(2) - 19.0).abs() <= 0.5);
    assert_eq!(book[0].1.row_height(2), rustsheet::model::ROW_H_PX);
    assert_eq!(book[1].1.row_height(0), rustsheet::model::ROW_H_PX);
    assert_eq!(book[0].1.row_heights().len(), 2);
    assert_eq!(book[1].1.row_heights().len(), 1);
    assert_eq!(book[0].1.raw(&r("A1")), "10");
    assert_eq!(book[0].1.max_row(), 0);
}

#[test]
fn xlsx_borders_round_trip() {
    use rustsheet::model::{BorderEdge, BorderSet, BorderWeight};
    let mut sheet = Sheet::new();
    sheet.set_raw(&r("A1"), "x");
    // full thin box + one colored medium side, partial set on another cell
    sheet.set_style(
        &r("A1"),
        Some(Style {
            borders: Some(BorderSet::all(BorderEdge {
                weight: BorderWeight::Thin,
                color: None,
            })),
            ..Default::default()
        }),
    );
    sheet.set_style(
        &r("B2"),
        Some(Style {
            borders: Some(BorderSet {
                top: Some(BorderEdge {
                    weight: BorderWeight::Medium,
                    color: Some([0, 0, 255]),
                }),
                bottom: Some(BorderEdge {
                    weight: BorderWeight::Thick,
                    color: None,
                }),
                ..Default::default()
            }),
            ..Default::default()
        }),
    );

    let path = std::env::temp_dir().join(format!("rustsheet_borders_{}.xlsx", std::process::id()));
    xlsx_io::save_file(&path, &[("S", &sheet, &[])]).unwrap();
    let book = xlsx_io::load_file(&path).unwrap();
    std::fs::remove_file(&path).ok();
    let loaded = &book[0].1;

    // written edges come back as set_border_* outputs — default-color
    // edges may read back black, which is the documented None→black
    // fallback
    let a1 = loaded.cell_style(&r("A1")).and_then(|s| s.borders).unwrap();
    for e in [a1.left, a1.right, a1.top, a1.bottom] {
        assert_eq!(
            e.map(|e| e.weight),
            Some(BorderWeight::Thin),
            "A1 side lost"
        );
    }
    let b2 = loaded.cell_style(&r("B2")).and_then(|s| s.borders).unwrap();
    assert_eq!(b2.top.map(|e| e.weight), Some(BorderWeight::Medium));
    assert_eq!(b2.top.and_then(|e| e.color), Some([0, 0, 255]));
    assert_eq!(b2.bottom.map(|e| e.weight), Some(BorderWeight::Thick));
    assert_eq!(b2.left, None);
    assert_eq!(b2.right, None);
    // untouched cells keep no border entry at all
    assert_eq!(loaded.cell_style(&r("C3")).and_then(|s| s.borders), None);
}

#[test]
fn xlsx_loads_row_ht_on_start_and_empty_tags_and_rejects_invalid_sizes() {
    let path = std::env::temp_dir().join(format!(
        "rustsheet_row_ht_attrs_{}.xlsx",
        std::process::id()
    ));
    xlsx_io::save_file(&path, &[("S", &Sheet::new(), &[])]).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(std::fs::read(&path).unwrap())).unwrap();
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if entry.name().unwrap() == "xl/worksheets/sheet1.xml" {
            data = br#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1" ht="30"><c r="A1" t="inlineStr"><is><t>cell</t></is></c></row><row r="2" ht="42.75"/><row r="3" ht="-1"/><row r="4" ht="NaN"/><row r="0" ht="30"/><row r="5" ht="0"/></sheetData></worksheet>"#.to_vec();
        }
        writer
            .start_file(entry.name().unwrap(), SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&data).unwrap();
    }
    std::fs::write(&path, writer.finish().unwrap().into_inner()).unwrap();
    let book = xlsx_io::load_file(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    let sheet = &book[0].1;
    assert_eq!(sheet.row_height(0), 40.0);
    assert_eq!(sheet.row_height(1), 57.0);
    for row in 2..5 {
        assert_eq!(sheet.row_height(row), rustsheet::model::ROW_H_PX);
    }
    assert_eq!(sheet.raw(&r("A1")), "cell");
    assert_eq!(sheet.row_heights().len(), 2);
}

#[test]
fn xlsx_merge_cells_round_trip() {
    let mut sheet = Sheet::new();
    sheet.set_raw(&r("A1"), "merged title");
    sheet.set_raw(&r("B1"), "hidden");
    sheet.set_raw(&r("A2"), "more");
    sheet.merge(0, 1, 0, 0).unwrap(); // A1:B1

    let path = std::env::temp_dir().join(format!("rustsheet_merges_{}.xlsx", std::process::id()));
    xlsx_io::save_file(&path, &[("S", &sheet, &[])]).unwrap();
    let book = xlsx_io::load_file(&path).unwrap();
    std::fs::remove_file(&path).ok();
    let loaded = &book[0].1;

    // the merge survived; anchor keeps content, covered cell reads
    // through to the anchor
    assert_eq!(loaded.merge_span(&r("A1")), Some((2, 1)));
    assert!(loaded.is_covered(&r("B1")));
    assert_eq!(loaded.merged_anchor(&r("B1")), r("A1"));
    assert_eq!(loaded.raw(&r("A1")), "merged title");
    assert_eq!(loaded.raw(&r("A2")), "more");
    assert_eq!(loaded.iter_merges().count(), 1);
}

#[test]
fn xlsx_overlapping_merges_load_tolerantly() {
    // hand-build a file with overlapping <mergeCell> entries — Excel
    // accepts the file and skips the losers; so do we
    let mut sheet = Sheet::new();
    sheet.merge(0, 1, 0, 0).unwrap();
    let path =
        std::env::temp_dir().join(format!("rustsheet_merges_bad_{}.xlsx", std::process::id()));
    xlsx_io::save_file(&path, &[("S", &sheet, &[])]).unwrap();
    // inject a second, overlapping mergeCell into the sheet xml
    let mut archive = zip::ZipArchive::new(Cursor::new(std::fs::read(&path).unwrap())).unwrap();
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if entry.name().unwrap() == "xl/worksheets/sheet1.xml" {
            let xml = String::from_utf8(data).unwrap();
            // the writer emits <mergeCells count="N">…</mergeCells>;
            // without it the replace below no-ops and the test is
            // vacuous, so fail loudly instead
            assert!(xml.contains("<mergeCells"), "no mergeCells emitted");
            let xml = xml.replace(
                "</mergeCells>",
                "<mergeCell ref=\"B1:C2\"/><mergeCell ref=\"oops\"/></mergeCells>",
            );
            data = xml.into_bytes();
        }
        writer
            .start_file(entry.name().unwrap(), SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&data).unwrap();
    }
    let out = writer.finish().unwrap().into_inner();
    std::fs::write(&path, out).unwrap();

    let book = xlsx_io::load_file(&path).unwrap();
    std::fs::remove_file(&path).ok();
    let loaded = &book[0].1;
    // the first valid merge applies; overlap + garbage are skipped
    assert_eq!(loaded.merge_span(&r("A1")), Some((2, 1)));
    assert_eq!(loaded.iter_merges().count(), 1);
}

#[test]
fn xlsx_line_style_round_trip() {
    let mut sheet = Sheet::new();
    sheet.set_col_style(
        1,
        Some(Style {
            bold: true,
            fill_color: Some([9, 9, 9]),
            ..Default::default()
        }),
    );
    sheet.set_row_style(
        3,
        Some(Style {
            italic: true,
            ..Default::default()
        }),
    );
    // a data cell on the styled row so the <row> element is written
    sheet.set_raw(&r("B4"), "x");
    let path =
        std::env::temp_dir().join(format!("rustsheet_linestyles_{}.xlsx", std::process::id()));
    xlsx_io::save_file(&path, &[("S", &sheet, &[])]).unwrap();
    let book = xlsx_io::load_file(&path).unwrap();
    std::fs::remove_file(&path).ok();
    let loaded = &book[0].1;
    let cs = loaded.col_style(1).expect("col style lost");
    assert!(cs.bold);
    assert_eq!(cs.fill_color, Some([9, 9, 9]));
    assert!(loaded.row_style(3).is_some_and(|s| s.italic));
    // resolution chains through both records — including a bare cell
    let s = loaded.style(&r("B4")).unwrap();
    assert!(s.bold && s.italic);
    assert!(loaded.style(&r("B20")).unwrap().bold);
}
