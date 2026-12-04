use rustsheet::engine::Sheet;
use rustsheet::model::{CellRef, HAlign, NumFmt, Style};
use rustsheet::xlsx_io;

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
    xlsx_io::save_file(&sheet, &path).unwrap();
    let loaded = xlsx_io::load_file(&path).unwrap();
    std::fs::remove_file(&path).ok();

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
    xlsx_io::save_file(&sheet, &path).unwrap();
    let loaded = xlsx_io::load_file(&path).unwrap();
    std::fs::remove_file(&path).ok();

    assert_eq!(loaded.value(&r("A1")).display(), "2026-12-04");
}
