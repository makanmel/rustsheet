use rustsheet::model::*;

#[test]
fn cellref_parse_basic() {
    assert_eq!("A1".parse::<CellRef>().unwrap(), CellRef { col: 0, row: 0 });
    assert_eq!("B3".parse::<CellRef>().unwrap(), CellRef { col: 1, row: 2 });
    assert_eq!(
        "AA10".parse::<CellRef>().unwrap(),
        CellRef { col: 26, row: 9 }
    );
    assert_eq!("a1".parse::<CellRef>().unwrap(), CellRef { col: 0, row: 0 });
    assert!("1A".parse::<CellRef>().is_err());
    assert!("".parse::<CellRef>().is_err());
    assert!("A0".parse::<CellRef>().is_err());
}

#[test]
fn cellref_display_roundtrip() {
    let r = CellRef { col: 27, row: 104 };
    assert_eq!(r.to_string(), "AB105");
    assert_eq!(r.to_string().parse::<CellRef>().unwrap(), r);
}

#[test]
fn cellref_col_name() {
    assert_eq!(CellRef::col_name(0), "A");
    assert_eq!(CellRef::col_name(25), "Z");
    assert_eq!(CellRef::col_name(26), "AA");
    assert_eq!(CellRef::col_name(27), "AB");
}

#[test]
fn value_display() {
    assert_eq!(Value::Number(12.0).display(), "12");
    assert_eq!(Value::Number(3.5).display(), "3.5");
    assert_eq!(Value::Number(-0.25).display(), "-0.25");
    assert_eq!(Value::Text("hi".into()).display(), "hi");
    assert_eq!(Value::Bool(true).display(), "TRUE");
    assert_eq!(Value::Bool(false).display(), "FALSE");
    assert_eq!(Value::Error("#DIV/0!".into()).display(), "#DIV/0!");
    // f64 accumulation noise must not leak into the display — Excel
    // caps at 15 significant digits, so 9.24+27.74*4+1.24 shows 93.7
    assert_eq!(Value::Number(93.69999999999999).display(), "93.7");
    assert_eq!(Value::Number(0.1 + 0.2).display(), "0.3");
    // real precision still comes through
    assert_eq!(Value::Number(0.125).display(), "0.125");
    assert_eq!(Value::Number(1234567.89).display(), "1234567.89");
}

#[test]
fn numfmt_presets_roundtrip() {
    // each dropdown preset's xlsx code must parse back to itself —
    // a format the UI offers can't round-trip unsupported
    for group in NumFmt::PRESET_GROUPS {
        for f in *group {
            assert_eq!(
                rustsheet::xlsx_io::parse_fmt_code(&f.xlsx_code()),
                Some(*f),
                "{:?}",
                f
            );
        }
    }
}

#[test]
fn date_value_display_and_arith_base() {
    // 1970-01-01 = day 0
    let epoch = Value::date_from_ymd(1970, 1, 1).unwrap();
    assert_eq!(epoch.display(), "1970-01-01");
    let d = Value::date_from_ymd(2026, 12, 3).unwrap();
    assert_eq!(d.display(), "2026-12-03");
    // leap year check: 2024-02-29 valid, 2023-02-29 invalid
    assert!(Value::date_from_ymd(2024, 2, 29).is_some());
    assert!(Value::date_from_ymd(2023, 2, 29).is_none());
    assert!(Value::date_from_ymd(2020, 13, 1).is_none());
}

#[test]
fn date_days_difference() {
    let a = Value::date_from_ymd(2026, 1, 10).unwrap();
    let b = Value::date_from_ymd(2026, 1, 1).unwrap();
    match (a, b) {
        (Value::Date(da), Value::Date(db)) => assert_eq!(da - db, 9),
        _ => panic!("expected dates"),
    }
}

#[test]
fn style_default_has_no_borders() {
    // the canonical "unstyled" shape must keep borders: None — an
    // all-None BorderSet is normalized away by BorderSet::or_none
    assert_eq!(Style::default().borders, None);
    assert_eq!(BorderSet::default().or_none(), None);
    let e = BorderEdge {
        weight: BorderWeight::Thin,
        color: None,
    };
    assert_eq!(BorderSet::all(e).or_none(), Some(BorderSet::all(e)));
}

#[test]
fn border_set_outside_marks_only_perimeter_sides() {
    let e = BorderEdge {
        weight: BorderWeight::Thick,
        color: Some([9, 9, 9]),
    };
    // range B2:D4 (cols 1..3, rows 1..3): interior cell C3 gets nothing
    let (c0, c1, r0, r1) = (1, 3, 1, 3);
    let inner = BorderSet::outside(2, 2, c0, c1, r0, r1, e);
    assert_eq!(inner, BorderSet::default());
    // top-left corner carries its two outer sides only
    let tl = BorderSet::outside(1, 1, c0, c1, r0, r1, e);
    assert_eq!(tl.left, Some(e));
    assert_eq!(tl.top, Some(e));
    assert_eq!(tl.right, None);
    assert_eq!(tl.bottom, None);
    // bottom-right corner, mirrored
    let br = BorderSet::outside(3, 3, c0, c1, r0, r1, e);
    assert_eq!(br.right, Some(e));
    assert_eq!(br.bottom, Some(e));
    assert_eq!(br.left, None);
    assert_eq!(br.top, None);
    // a single-cell selection is perimeter on all four sides
    assert_eq!(BorderSet::outside(0, 0, 0, 0, 0, 0, e), BorderSet::all(e));
    // a one-row range: top and bottom both perimeter everywhere
    let row = BorderSet::outside(2, 5, c0, c1, 5, 5, e);
    assert_eq!(row.top, Some(e));
    assert_eq!(row.bottom, Some(e));
    assert_eq!(row.left, None);
    assert_eq!(row.right, None);
}
