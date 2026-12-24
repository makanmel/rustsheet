use rustsheet::engine::Sheet;
use rustsheet::model::{CellRef, Value};

fn r(s: &str) -> CellRef {
    s.parse().unwrap()
}

fn num(sheet: &Sheet, s: &str) -> f64 {
    match sheet.value(&r(s)) {
        Value::Number(n) => *n,
        v => panic!("{s}: expected number, got {}", v.display()),
    }
}

#[test]
fn literal_typing() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "42");
    sh.set_raw(&r("A2"), "hello");
    sh.set_raw(&r("A3"), "TRUE");
    sh.set_raw(&r("A4"), "2026-12-03");
    assert_eq!(*sh.value(&r("A1")), Value::Number(42.0));
    assert_eq!(*sh.value(&r("A2")), Value::Text("hello".into()));
    assert_eq!(*sh.value(&r("A3")), Value::Bool(true));
    assert_eq!(
        *sh.value(&r("A4")),
        Value::date_from_ymd(2026, 12, 3).unwrap()
    );
    assert_eq!(*sh.value(&r("Z9")), Value::Empty);
}

#[test]
fn empty_clears_cell() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "42");
    sh.set_raw(&r("A1"), "");
    assert_eq!(*sh.value(&r("A1")), Value::Empty);
    assert_eq!(sh.raw(&r("A1")), "");
}

#[test]
fn formula_arithmetic_and_refs() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "10");
    sh.set_raw(&r("A2"), "4");
    sh.set_raw(&r("B1"), "=A1+A2*2");
    sh.set_raw(&r("B2"), "=(A1+A2)/2");
    sh.set_raw(&r("B3"), "=A1/A2-A1");
    assert_eq!(num(&sh, "B1"), 18.0);
    assert_eq!(num(&sh, "B2"), 7.0);
    assert_eq!(num(&sh, "B3"), -7.5);
}

#[test]
fn formula_recalc_on_change() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "1");
    sh.set_raw(&r("B1"), "=A1*10");
    sh.set_raw(&r("C1"), "=B1+1");
    assert_eq!(num(&sh, "C1"), 11.0);
    sh.set_raw(&r("A1"), "2");
    assert_eq!(num(&sh, "B1"), 20.0);
    assert_eq!(num(&sh, "C1"), 21.0);
}

#[test]
fn range_functions() {
    let mut sh = Sheet::new();
    for (cell, v) in [("A1", "1"), ("A2", "2"), ("A3", "3"), ("B1", "10")] {
        sh.set_raw(&r(cell), v);
    }
    sh.set_raw(&r("A4"), "text"); // ignored by aggregates
    sh.set_raw(&r("C1"), "=SUM(A1:B3)");
    sh.set_raw(&r("C2"), "=AVG(A1:A3)");
    sh.set_raw(&r("C3"), "=MIN(A1:B3)");
    sh.set_raw(&r("C4"), "=MAX(A1:B3)");
    assert_eq!(num(&sh, "C1"), 16.0);
    assert_eq!(num(&sh, "C2"), 2.0);
    assert_eq!(num(&sh, "C3"), 1.0);
    assert_eq!(num(&sh, "C4"), 10.0);
}

#[test]
fn logical_functions() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "5");
    sh.set_raw(&r("B1"), "=IF(A1>3;\"big\";\"small\")");
    sh.set_raw(&r("B2"), "=IF(A1>10;\"big\";\"small\")");
    sh.set_raw(&r("B3"), "=IF(A1>10;\"big\")");
    // lazy branch: the losing branch is not evaluated (no #DIV/0!)
    sh.set_raw(&r("B4"), "=IF(A1>3;1;1/0)");
    sh.set_raw(&r("C1"), "=AND(A1>3;A1<10)");
    sh.set_raw(&r("C2"), "=OR(A1>10;A1<3)");
    sh.set_raw(&r("C3"), "=NOT(A1>3)");
    sh.set_raw(&r("D1"), "=ABS(-2.5)");
    sh.set_raw(&r("D2"), "=ROUND(3.14159;2)");
    assert_eq!(sh.value(&r("B1")).display(), "big");
    assert_eq!(sh.value(&r("B2")).display(), "small");
    assert_eq!(sh.value(&r("B3")).display(), "FALSE");
    assert_eq!(num(&sh, "B4"), 1.0);
    assert_eq!(sh.value(&r("C1")).display(), "TRUE");
    assert_eq!(sh.value(&r("C2")).display(), "FALSE");
    assert_eq!(sh.value(&r("C3")).display(), "FALSE");
    assert_eq!(num(&sh, "D1"), 2.5);
    assert_eq!(num(&sh, "D2"), 3.14);
}

#[test]
fn count_functions() {
    let mut sh = Sheet::new();
    for (cell, v) in [("A1", "1"), ("A2", "2"), ("A3", "txt")] {
        sh.set_raw(&r(cell), v);
    }
    sh.set_raw(&r("B1"), "=COUNT(A1:A5)");
    sh.set_raw(&r("B2"), "=COUNTA(A1:A5)");
    sh.set_raw(&r("B3"), "=COUNTA(A1:A3;\"x\")");
    assert_eq!(num(&sh, "B1"), 2.0);
    assert_eq!(num(&sh, "B2"), 3.0);
    assert_eq!(num(&sh, "B3"), 4.0);
}

#[test]
fn function_average_synonym() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "4");
    sh.set_raw(&r("A2"), "8");
    sh.set_raw(&r("B1"), "=AVERAGE(A1:A2)");
    assert_eq!(num(&sh, "B1"), 6.0);
    // lowercase spelling works too — names normalize to uppercase
    sh.set_raw(&r("B2"), "=average(A1;A2)");
    assert_eq!(num(&sh, "B2"), 6.0);
}

#[test]
fn missing_operands_and_empty_args() {
    let mut sh = Sheet::new();
    // `B4=` — trailing missing operand compares against Empty
    sh.set_raw(&r("A1"), "=B4=");
    match sh.value(&r("A1")) {
        Value::Bool(b) => assert!(b),
        v => panic!("got {}", v.display()),
    }
    // `A1=""` — empty cell equals empty text (Excel semantics)
    sh.set_raw(&r("A2"), "=A3=\"\"");
    match sh.value(&r("A2")) {
        Value::Bool(b) => assert!(b),
        v => panic!("got {}", v.display()),
    }
    // `IF(B4=;;expr)` — empty arg slot: TRUE branch is Empty (blank),
    // FALSE branch evaluates normally
    sh.set_raw(&r("B4"), "5");
    sh.set_raw(&r("A3"), "=IF(B4=;;(B4-B3)*1000)");
    assert_eq!(num(&sh, "A3"), 5000.0);
    // B4 cleared → condition true → empty result
    sh.set_raw(&r("B4"), "");
    assert_eq!(sh.value(&r("A3")).display(), "");
}

#[test]
fn function_date_and_parts() {
    let mut sh = Sheet::new();
    // DATE normalizes overflow like Excel: month 13 → next January,
    // Feb 29 on a non-leap year rolls to Mar 1
    sh.set_raw(&r("A1"), "=DATE(2024;13;1)");
    assert_eq!(sh.value(&r("A1")).display(), "2025-01-01");
    sh.set_raw(&r("A2"), "=DATE(2023;2;29)");
    assert_eq!(sh.value(&r("A2")).display(), "2023-03-01");
    // leap year keeps Feb 29
    sh.set_raw(&r("A3"), "=DATE(2024;2;29)");
    assert_eq!(sh.value(&r("A3")).display(), "2024-02-29");
    sh.set_raw(&r("B1"), "=YEAR(2024-02-29)");
    sh.set_raw(&r("B2"), "=MONTH(2024-02-29)");
    sh.set_raw(&r("B3"), "=DAY(2024-02-29)");
    assert_eq!(num(&sh, "B1"), 2024.0);
    assert_eq!(num(&sh, "B2"), 2.0);
    assert_eq!(num(&sh, "B3"), 29.0);
    sh.set_raw(&r("C1"), "=TODAY()");
    match sh.value(&r("C1")) {
        Value::Date(d) => {
            let want = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
                / 86400;
            assert!((d - want as i64).abs() <= 1);
        }
        v => panic!("got {}", v.display()),
    }
}

#[test]
fn function_edate_month_end() {
    let mut sh = Sheet::new();
    // month-end clamp: Jan 31 + 1 → Feb 29 on leap, Feb 28 otherwise
    sh.set_raw(&r("A1"), "=EDATE(2024-01-31;1)");
    assert_eq!(sh.value(&r("A1")).display(), "2024-02-29");
    sh.set_raw(&r("A2"), "=EDATE(2023-01-31;1)");
    assert_eq!(sh.value(&r("A2")).display(), "2023-02-28");
    sh.set_raw(&r("A3"), "=EDATE(2024-12-15;2)");
    assert_eq!(sh.value(&r("A3")).display(), "2025-02-15");
}

#[test]
fn function_datedif_units() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "=DATEDIF(2024-01-15;2025-03-16;\"D\")");
    sh.set_raw(&r("A2"), "=DATEDIF(2024-01-15;2025-03-16;\"M\")");
    sh.set_raw(&r("A3"), "=DATEDIF(2024-01-15;2025-03-16;\"Y\")");
    sh.set_raw(&r("A4"), "=DATEDIF(2024-01-15;2025-03-16;\"MD\")");
    sh.set_raw(&r("A5"), "=DATEDIF(2024-01-15;2025-03-16;\"YM\")");
    sh.set_raw(&r("A6"), "=DATEDIF(2024-01-15;2025-03-16;\"YD\")");
    assert_eq!(num(&sh, "A1"), 426.0);
    assert_eq!(num(&sh, "A2"), 14.0);
    assert_eq!(num(&sh, "A3"), 1.0);
    assert_eq!(num(&sh, "A4"), 1.0);
    assert_eq!(num(&sh, "A5"), 2.0);
    assert_eq!(num(&sh, "A6"), 60.0);
    // DATEIF alias + reversed range error
    sh.set_raw(&r("B1"), "=DATEIF(2024-01-15;2025-03-16;\"M\")");
    assert_eq!(num(&sh, "B1"), 14.0);
    sh.set_raw(&r("B2"), "=DATEDIF(2025-01-01;2024-01-01;\"D\")");
    match sh.value(&r("B2")) {
        Value::Error(e) => assert_eq!(e, "#NUM!"),
        v => panic!("got {}", v.display()),
    }
}

#[test]
fn function_pmt_variants() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "=PMT(0.01;12;-1200)");
    assert!((num(&sh, "A1") - 106.6185).abs() < 0.01);
    // rate 0 → straight division
    sh.set_raw(&r("A2"), "=PMT(0;12;-1200)");
    assert_eq!(num(&sh, "A2"), 100.0);
    // type=1 (annuity due) with an empty fv slot in between
    sh.set_raw(&r("A3"), "=PMT(0.01;12;-1200;;1)");
    assert!((num(&sh, "A3") - 105.564).abs() < 0.01);
}

#[test]
fn cross_sheet_refs() {
    let mut s1 = Sheet::new();
    let mut s2 = Sheet::new();
    s2.set_raw(&r("A1"), "42");
    s1.set_raw(&r("B1"), "=Sheet2!A1+8");
    // before the workbook map arrives the ref reads as empty
    assert_eq!(num(&s1, "B1"), 8.0);
    s1.set_extern("Sheet1", &[("Sheet2", &s2)]);
    assert_eq!(num(&s1, "B1"), 50.0);
    // quoted name + range on the other sheet
    let mut s3 = Sheet::new();
    s3.set_raw(&r("A1"), "1");
    s3.set_raw(&r("A2"), "2");
    s1.set_raw(&r("B2"), "=SUM('My Data'!A1:A2)");
    s1.set_extern("Sheet1", &[("Sheet2", &s2), ("My Data", &s3)]);
    assert_eq!(num(&s1, "B2"), 3.0);
    // case-insensitive sheet lookup, unknown sheet → empty
    s1.set_raw(&r("B3"), "=SHEET2!A1");
    assert_eq!(num(&s1, "B3"), 42.0);
    s1.set_raw(&r("B4"), "=Nope!A1");
    assert_eq!(s1.value(&r("B4")).display(), "");
    // digit-leading sheet name: =IF(B3=;;(B3-2023!B367)*1000)
    let mut s4 = Sheet::new();
    s4.set_raw(&r("B367"), "2");
    s1.set_raw(&r("B5"), "5");
    s1.set_raw(&r("B6"), "=IF(B5=;;(B5-2023!B367)*1000)");
    s1.set_extern(
        "Sheet1",
        &[("Sheet2", &s2), ("My Data", &s3), ("2023", &s4)],
    );
    assert_eq!(num(&s1, "B6"), 3000.0);
}

#[test]
fn postfix_percent() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("C2"), "100");
    sh.set_raw(&r("D2"), "4");
    sh.set_raw(&r("E1"), "=C2*D2*3%");
    assert_eq!(num(&sh, "E1"), 12.0);
    sh.set_raw(&r("E2"), "=50%");
    assert_eq!(num(&sh, "E2"), 0.5);
}

#[test]
fn qualified_range_repeated_sheet_eval() {
    // the user's shape: IF over an external range written with the
    // qualifier on both endpoints
    let mut sh = Sheet::new();
    let mut s22 = Sheet::new();
    s22.set_raw(&r("B367"), "10");
    s22.set_raw(&r("B368"), "20");
    sh.set_extern("Main", &[("2022", &s22)]);
    sh.set_raw(&r("B3"), "30");
    sh.set_raw(&r("A1"), "=IF(2022!B367=;;AVERAGE(2022!B367:2022!B372;B3))");
    // B367 isn't empty → else branch → AVERAGE(10,20,30) = 20
    assert_eq!(num(&sh, "A1"), 20.0);
    // empty ref → trailing `=` holds → the skipped arg is Empty
    sh.set_raw(&r("A2"), "=IF(2022!B999=;;AVERAGE(2022!B367:2022!B372;B3))");
    match sh.value(&r("A2")) {
        Value::Empty => {}
        v => panic!("got {}", v.display()),
    }
}

#[test]
fn blank_text_in_arith_is_zero() {
    // an empty-string formula result is Text("") — arithmetic must
    // treat it as 0 rather than dying with #ERR!
    let mut sh = Sheet::new();
    sh.set_raw(&r("B1"), "100");
    sh.set_raw(&r("C1"), "0.5");
    sh.set_raw(&r("D1"), "=\"\"");
    sh.set_raw(&r("E1"), "=B1*C1-D1");
    assert_eq!(num(&sh, "E1"), 50.0);
    // numeric-looking text parses like Excel coerces it
    sh.set_raw(&r("D2"), "=\"12\"");
    sh.set_raw(&r("E2"), "=D2+0");
    assert_eq!(num(&sh, "E2"), 12.0);
    // real text still errors
    sh.set_raw(&r("D3"), "=\"abc\"");
    sh.set_raw(&r("E3"), "=D3+0");
    match sh.value(&r("E3")) {
        Value::Error(_) => {}
        v => panic!("got {}", v.display()),
    }
}

#[test]
fn function_mixed_args_and_case() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "2");
    sh.set_raw(&r("B1"), "=sum(A1;3;4)");
    assert_eq!(num(&sh, "B1"), 9.0);
    sh.set_raw(&r("B2"), "=NOSUCH(1)");
    match sh.value(&r("B2")) {
        Value::Error(e) => assert_eq!(e, "#NAME?"),
        v => panic!("got {}", v.display()),
    }
}

#[test]
fn bool_coercion_in_arithmetic() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "=TRUE+1");
    sh.set_raw(&r("A2"), "=FALSE*5");
    assert_eq!(num(&sh, "A1"), 2.0);
    assert_eq!(num(&sh, "A2"), 0.0);
}

#[test]
fn comparisons_yield_bool() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "=2>1");
    sh.set_raw(&r("A2"), "=2<>2");
    sh.set_raw(&r("A3"), "=\"a\"=\"a\"");
    assert_eq!(*sh.value(&r("A1")), Value::Bool(true));
    assert_eq!(*sh.value(&r("A2")), Value::Bool(false));
    assert_eq!(*sh.value(&r("A3")), Value::Bool(true));
}

#[test]
fn date_arithmetic() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "2026-01-01");
    sh.set_raw(&r("B1"), "=A1+9"); // date + num -> date
    sh.set_raw(&r("B2"), "=B1-A1"); // date - date -> days
    sh.set_raw(&r("B3"), "=2026-12-31-1"); // literal - num -> date
    assert_eq!(
        *sh.value(&r("B1")),
        Value::date_from_ymd(2026, 1, 10).unwrap()
    );
    assert_eq!(num(&sh, "B2"), 9.0);
    assert_eq!(
        *sh.value(&r("B3")),
        Value::date_from_ymd(2026, 12, 30).unwrap()
    );
}

#[test]
fn errors_propagate() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "=1/0");
    match sh.value(&r("A1")) {
        Value::Error(e) => assert_eq!(e, "#DIV/0!"),
        v => panic!("got {}", v.display()),
    }
    sh.set_raw(&r("A2"), "=A1+1"); // error propagates
    match sh.value(&r("A2")) {
        Value::Error(e) => assert_eq!(e, "#DIV/0!"),
        v => panic!("got {}", v.display()),
    }
    sh.set_raw(&r("A3"), "=1+"); // parse error
    match sh.value(&r("A3")) {
        Value::Error(e) => assert_eq!(e, "#ERR!"),
        v => panic!("got {}", v.display()),
    }
}

#[test]
fn text_plus_number_is_error() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "abc");
    sh.set_raw(&r("B1"), "=A1+1");
    match sh.value(&r("B1")) {
        Value::Error(e) => assert_eq!(e, "#ERR!"),
        v => panic!("got {}", v.display()),
    }
}

#[test]
fn cycle_detection() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "=B1+1");
    sh.set_raw(&r("B1"), "=A1+1");
    match sh.value(&r("A1")) {
        Value::Error(e) => assert_eq!(e, "#CYCLE!"),
        v => panic!("A1 got {}", v.display()),
    }
    match sh.value(&r("B1")) {
        Value::Error(e) => assert_eq!(e, "#CYCLE!"),
        v => panic!("B1 got {}", v.display()),
    }
    // dependent of cycle also errors
    sh.set_raw(&r("C1"), "=A1*2");
    match sh.value(&r("C1")) {
        Value::Error(e) => assert_eq!(e, "#CYCLE!"),
        v => panic!("C1 got {}", v.display()),
    }
    // breaking the cycle recovers
    sh.set_raw(&r("B1"), "5");
    assert_eq!(num(&sh, "A1"), 6.0);
    assert_eq!(num(&sh, "C1"), 12.0);
}

#[test]
fn self_reference_is_cycle() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "=A1+1");
    match sh.value(&r("A1")) {
        Value::Error(e) => assert_eq!(e, "#CYCLE!"),
        v => panic!("got {}", v.display()),
    }
}

#[test]
fn empty_cell_in_arithmetic_is_zero() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "=B5+1");
    assert_eq!(num(&sh, "A1"), 1.0);
    // empty ignored in SUM
    sh.set_raw(&r("A2"), "=SUM(B1:B10)");
    assert_eq!(num(&sh, "A2"), 0.0);
}

#[test]
fn insert_row_shifts_cells_and_refs() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "1");
    sh.set_raw(&r("A2"), "2");
    sh.set_raw(&r("B1"), "=A2*10");
    sh.set_raw(&r("C1"), "=SUM(A1:A2)");

    sh.insert_row(1); // new row 2 (index 1)

    assert_eq!(sh.raw(&r("A1")), "1");
    assert_eq!(sh.raw(&r("A3")), "2");
    // refs past the insert point re-target
    assert_eq!(sh.raw(&r("B1")), "=(A3*10)");
    // ranges grow to keep covering the moved cell
    assert_eq!(sh.raw(&r("C1")), "=SUM(A1:A3)");
    assert_eq!(num(&sh, "B1"), 20.0);
}

#[test]
fn delete_row_drops_line_and_breaks_refs() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "1");
    sh.set_raw(&r("A2"), "2");
    sh.set_raw(&r("A3"), "3");
    sh.set_raw(&r("B1"), "=A2+10"); // ref into the deleted row
    sh.set_raw(&r("B3"), "=A3+10"); // survives on row 3, slides to B2
    sh.set_raw(&r("C1"), "=SUM(A1:A3)");
    sh.set_raw(&r("C3"), "=SUM(A2:A2)"); // range entirely on deleted line

    sh.delete_row(1); // delete row 2

    assert_eq!(sh.raw(&r("A2")), "3");
    assert_eq!(sh.raw(&r("B1")), "=(#REF!+10)");
    assert_eq!(sh.raw(&r("B2")), "=(A2+10)");
    assert_eq!(sh.raw(&r("C1")), "=SUM(A1:A2)");
    assert_eq!(sh.raw(&r("C2")), "=SUM(#REF!)");
    match sh.value(&r("B1")) {
        Value::Error(e) => assert_eq!(e, "#REF!"),
        v => panic!("got {}", v.display()),
    }
}

#[test]
fn insert_delete_col() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "1");
    sh.set_raw(&r("B1"), "2");
    sh.set_raw(&r("C1"), "=B1*10");

    sh.insert_col(1); // new column B
    assert_eq!(sh.raw(&r("C1")), "2");
    assert_eq!(sh.raw(&r("D1")), "=(C1*10)");

    sh.delete_col(0); // delete column A
    assert_eq!(sh.raw(&r("B1")), "2");
    assert_eq!(sh.raw(&r("C1")), "=(B1*10)");
    assert_eq!(num(&sh, "C1"), 20.0);
}

#[test]
fn clear_keeps_style() {
    use rustsheet::model::Style;
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "5");
    sh.set_style(&r("A1"), Some(Style::default()));
    // Delete key = set_raw("") — content goes, style stays
    sh.set_raw(&r("A1"), "");
    assert_eq!(sh.raw(&r("A1")), "");
    assert!(sh.cell_style(&r("A1")).is_some());
    // clearing an unstyled cell still drops it entirely
    sh.set_raw(&r("B1"), "x");
    sh.set_raw(&r("B1"), "");
    assert!(sh.cell(&r("B1")).is_none());
}

#[test]
fn anchored_refs_evaluate() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("F1"), "100");
    sh.set_raw(&r("H1"), "25");
    sh.set_raw(&r("B2"), "=$F$1/$H$1");
    assert_eq!(num(&sh, "B2"), 4.0);
    // anchors survive a recalc after the target changes
    sh.set_raw(&r("H1"), "50");
    assert_eq!(num(&sh, "B2"), 2.0);
    // malformed anchor is an error, not a silent drop
    sh.set_raw(&r("B3"), "=$FOO");
    match sh.value(&r("B3")) {
        Value::Error(_) => {}
        v => panic!("expected error, got {}", v.display()),
    }
}

#[test]
fn sumif_countif() {
    let mut sh = Sheet::new();
    for (cell, v) in [
        ("A1", "cat"),
        ("A2", "dog"),
        ("A3", "cat"),
        ("A4", "bird"),
        ("B1", "10"),
        ("B2", "20"),
        ("B3", "30"),
        ("B4", "40"),
    ] {
        sh.set_raw(&r(cell), v);
    }
    // text criteria sums the aligned cells of B
    sh.set_raw(&r("E1"), "=SUMIF(A1:A4;\"cat\";B1:B4)");
    assert_eq!(num(&sh, "E1"), 40.0);
    // no sum_range → sums the criteria range itself
    sh.set_raw(&r("C1"), "=SUMIF(B1:B4;\">15\")");
    assert_eq!(num(&sh, "C1"), 90.0);
    // numeric prefix criteria
    sh.set_raw(&r("C2"), "=COUNTIF(B1:B4;\">=20\")");
    assert_eq!(num(&sh, "C2"), 3.0);
    // wildcard match, case-insensitive
    sh.set_raw(&r("C3"), "=COUNTIF(A1:A4;\"c*\")");
    assert_eq!(num(&sh, "C3"), 2.0);
    // criteria can come from a cell
    sh.set_raw(&r("D1"), "cat");
    sh.set_raw(&r("C4"), "=SUMIF(A1:A4;D1;B1:B4)");
    assert_eq!(num(&sh, "C4"), 40.0);
}

#[test]
fn remaining_simple_functions() {
    let mut sh = Sheet::new();
    for (cell, value) in [
        ("A1", "10"),
        ("A2", "20"),
        ("A3", "20"),
        ("A4", "40"),
        ("B1", "ten"),
        ("B2", "first"),
        ("B3", "last"),
        ("B4", "forty"),
        ("D1", "Cat"),
        ("E1", "dog"),
        ("F1", "cow"),
        ("D2", "1"),
        ("E2", "2"),
        ("F2", "3"),
    ] {
        sh.set_raw(&r(cell), value);
    }
    for (formula, expected) in [
        ("=MEDIAN(A1:A3)", "20"),
        ("=MEDIAN(A1:A4)", "20"),
        ("=MEDIAN(A1;40)", "25"),
        ("=MEDIAN(D1:F2)", "2"),
        ("=MEDIAN(Z1:Z2)", "#DIV/0!"),
        ("=MEDIAN(1;1/0)", "#DIV/0!"),
        ("=MEDIAN()", "#ERR!"),
        ("=VLOOKUP(20;A1:B4;2)", "first"),
        ("=VLOOKUP(20;B4:A1;2;FALSE)", "first"),
        ("=VLOOKUP(20;A1:B4;2;TRUE)", "last"),
        ("=VLOOKUP(30;A1:B4;2;TRUE)", "last"),
        ("=VLOOKUP(99;A1:B4;2;TRUE)", "forty"),
        ("=VLOOKUP(5;A1:B4;2;TRUE)", "#N/A"),
        ("=VLOOKUP(30;A1:B4;2)", "#N/A"),
        ("=HLOOKUP(\"c?T\";D1:F2;2)", "1"),
        ("=HLOOKUP(\"c*\";D1:F2;2;FALSE)", "1"),
        ("=HLOOKUP(\"cat\";D1:F2;2;TRUE)", "1"),
        ("=HLOOKUP(\"missing\";D1:F2;2)", "#N/A"),
        ("=VLOOKUP(10;A1;1)", "10"),
        ("=VLOOKUP(10;A1:B4;0)", "#ERR!"),
        ("=VLOOKUP(10;A1:B4;3)", "#ERR!"),
        ("=HLOOKUP(\"cat\";D1:F2;3)", "#ERR!"),
        ("=VLOOKUP(10;A1:B4)", "#ERR!"),
        ("=VLOOKUP(10;42;1)", "#ERR!"),
        ("=VLOOKUP(1/0;A1:B4;2)", "#DIV/0!"),
        ("=VLOOKUP(10;A1:B4;1/0)", "#DIV/0!"),
        ("=VLOOKUP(10;A1:B4;2;1/0)", "#DIV/0!"),
        ("=TEXT(1234.5;\"#,##0.00\")", "1,234.50"),
        ("=TEXT(0.125;\"0.0%\")", "12.5%"),
        ("=TEXT(12;\"0.00\")", "12.00"),
        ("=TEXT(DATE(2024;2;29);\"yyyy-mm-dd\")", "2024-02-29"),
        ("=TEXT(0;\"yyyy-mm-dd\")", "1970-01-01"),
        ("=TEXT(12.5;\"General\")", "12.5"),
        ("=TEXT(1/0;\"0\")", "#DIV/0!"),
        ("=TEXT(1;2)", "#ERR!"),
        ("=TEXT(1)", "#ERR!"),
        ("=LEFT(\"\u{e9}\u{732b}\u{1f642}ab\";2)", "\u{e9}\u{732b}"),
        ("=RIGHT(\"\u{e9}\u{732b}\u{1f642}ab\";3)", "\u{1f642}ab"),
        (
            "=MID(\"\u{e9}\u{732b}\u{1f642}ab\";2;2)",
            "\u{732b}\u{1f642}",
        ),
        ("=MID(\"abc\";9;2)", ""),
        ("=RIGHT(\"abc\";99)", "abc"),
        ("=LEFT(\"abc\";0)", ""),
        ("=RIGHT(\"abc\";0)", ""),
        ("=LEFT(1234;2.9)", "12"),
        ("=MID(\"abc\";0;2)", "#ERR!"),
        ("=MID(\"abc\";1;-1)", "#ERR!"),
        ("=LEFT(\"abc\";-1)", "#ERR!"),
        ("=RIGHT(\"abc\";\"x\")", "#ERR!"),
        ("=LEFT(1/0;2)", "#DIV/0!"),
        ("=MID(\"abc\";1)", "#ERR!"),
        ("=RIGHT(\"abc\";1;2)", "#ERR!"),
        (
            "=CONCAT(\"Hi \";12;TRUE;Z1;DATE(2024;1;1))",
            "Hi 12TRUE2024-01-01",
        ),
        ("=CONCAT(\"x\";1/0)", "#DIV/0!"),
        ("=CONCAT()", "#ERR!"),
        ("=NOW(1)", "#ERR!"),
    ] {
        sh.set_raw(&r("H1"), formula);
        assert_eq!(sh.value(&r("H1")).display(), expected, "{formula}");
    }
    let other = sh.clone();
    sh.set_extern("Main", &[("Data", &other)]);
    sh.set_raw(&r("H1"), "=VLOOKUP(40;Data!A1:B4;2)");
    assert_eq!(sh.value(&r("H1")), &Value::Text("forty".into()));
    sh.set_raw(&r("H1"), "=MEDIAN(Data!A1:A4)");
    assert_eq!(num(&sh, "H1"), 20.0);
    sh.set_raw(&r("B1"), "=1/0");
    sh.set_raw(&r("H1"), "=VLOOKUP(10;A1:B4;2)");
    assert_eq!(sh.value(&r("H1")).display(), "#DIV/0!");
    sh.set_raw(&r("B1"), "");
    assert_eq!(sh.value(&r("H1")), &Value::Empty);
}

#[test]
fn function_now_fractional_serial() {
    let serial = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
            / 86400.0
    };
    let before = serial();
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "=NOW()");
    let after = serial();
    let actual = num(&sh, "A1");
    assert!(actual >= before && actual <= after);
    assert!(actual.fract() >= 0.0 && actual.fract() < 1.0);
}

#[test]
fn google_sheets_formula_date_format_and_blank_condition() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A2"), "2024-01-15");
    let cases = [
        (r#"=IF(A2<>"";TEXT(A2;"yyyy-mm");"")"#, "2024-01"),
        (r#"=TEXT(A2;"yyyy-mm")"#, "2024-01"),
        (r#"=IF(A2;1;0)"#, "1"),
        (r#"=IF(0;1)"#, "FALSE"),
        (r#"=IF(0;1;)"#, ""),
        (r#"=IF(0;1;"")"#, ""),
    ];
    for (formula, expected) in cases {
        sh.set_raw(&r("B2"), formula);
        assert_eq!(sh.value(&r("B2")).display(), expected, "{formula}");
    }
    sh.set_raw(&r("A2"), "");
    sh.set_raw(&r("B2"), cases[0].0);
    assert_eq!(sh.value(&r("B2")), &Value::Text(String::new()));
}

#[test]
fn text_common_date_tokens_and_if_coercion() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A2"), "2024-01-05");
    sh.set_raw(&r("C2"), r#"yyyy" year "mm"#);
    for (formula, expected) in [
        (r#"=TEXT(A2;"yyyy")"#, "2024"),
        (r#"=TEXT(A2;"yy/mm/dd")"#, "24/01/05"),
        (r#"=TEXT(A2;"m/d/yyyy")"#, "1/5/2024"),
        (r#"=TEXT(A2;"dd.mm.yyyy")"#, "05.01.2024"),
        (r#"=TEXT(A2;"YYYY-MM")"#, "2024-01"),
        (r#"=TEXT(A2;"mm-dd")"#, "01-05"),
        (r#"=TEXT(A2;"mm")"#, "01"),
        (r#"=TEXT(A2;"dd")"#, "05"),
        (r#"=TEXT(A2;"yyyy\-mm\-dd")"#, "2024-01-05"),
        (r#"=TEXT(A2;C2)"#, "2024 year 01"),
        (r#"=TEXT(0;"yyyy-mm")"#, "1970-01"),
        (r#"=TEXT(19723.5;"yyyy-mm-dd")"#, "2024-01-01"),
        (
            r#"=TEXT(100000000000000000000;"0.00")"#,
            "100000000000000000000.00",
        ),
        (r#"=IF(1;"yes";"no")"#, "yes"),
        (r#"=IF(-1;"yes";"no")"#, "yes"),
        (r#"=IF(0;"yes";"no")"#, "no"),
        (r#"=IF(DATE(1970;1;1);"yes";"no")"#, "no"),
        (r#"=IF(A2;TEXT(A2;"yyyy-mm");"")"#, "2024-01"),
        (r#"=IF(42<>"";1;0)"#, "1"),
        (r#"=IF(""=42;1;0)"#, "0"),
        (r#"=IF(0="";1;0)"#, "0"),
        (r#"=IF(1/0;1;0)"#, "#DIV/0!"),
    ] {
        sh.set_raw(&r("B2"), formula);
        assert_eq!(sh.value(&r("B2")).display(), expected, "{formula}");
    }
    sh.set_raw(&r("A2"), r#"="""#);
    sh.set_raw(&r("B2"), r#"=IF(A2<>"";TEXT(A2;"yyyy-mm");"")"#);
    assert_eq!(sh.value(&r("B2")), &Value::Text(String::new()));
}

#[test]
fn iferror_preserves_non_error_values_and_skips_fallback() {
    let mut sh = Sheet::new();
    for (formula, expected) in [
        ("=IFERROR(42;1/0)", Value::Number(42.0)),
        ("=IFERROR(0;UNKNOWN())", Value::Number(0.0)),
        ("=IFERROR(FALSE;1/0)", Value::Bool(false)),
        (r#"=IFERROR("";1/0)"#, Value::Text(String::new())),
        (r#"=IFERROR("hello";1/0)"#, Value::Text("hello".into())),
        ("=IFERROR(Z99;1/0)", Value::Empty),
        (
            "=IFERROR(DATE(2024;1;1);1/0)",
            Value::date_from_ymd(2024, 1, 1).unwrap(),
        ),
        ("=IFERROR(1;IFERROR(1/0;1/0))", Value::Number(1.0)),
    ] {
        sh.set_raw(&r("A1"), formula);
        assert_eq!(sh.value(&r("A1")), &expected, "{formula}");
    }
}

#[test]
fn iferror_catches_errors_and_propagates_only_evaluated_fallback_errors() {
    let mut sh = Sheet::new();
    for (formula, expected) in [
        ("=IFERROR(1/0;1440)", Value::Number(1440.0)),
        ("=IFERROR(UNKNOWN();1440)", Value::Number(1440.0)),
        ("=IFERROR(#REF!;1440)", Value::Number(1440.0)),
        ("=IFERROR(LEFT(1;-1);1440)", Value::Number(1440.0)),
        ("=IFERROR(VLOOKUP(99;B1:B2;1);1440)", Value::Number(1440.0)),
        ("=IFERROR(1/0;IFERROR(1/0;7))", Value::Number(7.0)),
        (
            "=IFERROR(1/0;IFERROR(1/0;1/0))",
            Value::Error("#DIV/0!".into()),
        ),
        ("=IFERROR(1/0;UNKNOWN())", Value::Error("#NAME?".into())),
    ] {
        sh.set_raw(&r("A1"), formula);
        assert_eq!(sh.value(&r("A1")), &expected, "{formula}");
    }
    sh.set_raw(&r("B1"), "=1/0");
    sh.set_raw(&r("A1"), "=IFERROR(B1;7)");
    assert_eq!(sh.value(&r("A1")), &Value::Number(7.0));
    sh.set_raw(&r("B1"), "9");
    assert_eq!(sh.value(&r("A1")), &Value::Number(9.0));
}

#[test]
fn error_functions_reject_bad_arity() {
    let mut sh = Sheet::new();
    for formula in [
        "=IFERROR()",
        "=IFERROR(1)",
        "=IFERROR(1;2;3)",
        "=ISERROR()",
        "=ISERROR(1;2)",
    ] {
        sh.set_raw(&r("A1"), formula);
        assert_eq!(
            sh.value(&r("A1")),
            &Value::Error("#ERR!".into()),
            "{formula}"
        );
    }
}

#[test]
fn iferror_handles_dotted_google_sheets_and_excel_export_names() {
    let mut sh = Sheet::new();
    for name in [
        "__xludf.DUMMYFUNCTION",
        "_xlfn.UNKNOWN",
        "__xludf.dummyfunction",
    ] {
        let unknown = format!(r#"{name}("QUERY(A:D; 'select A'); A1&B1")"#);
        rustsheet::formula::parse_formula(&unknown)
            .expect("dotted name must parse, not fail lexing");
        sh.set_raw(&r("A1"), &format!("={unknown}"));
        assert_eq!(sh.value(&r("A1")), &Value::Error("#NAME?".into()));
        let formula = format!("=IFERROR({unknown};1440)");
        sh.set_raw(&r("A1"), &formula);
        assert_eq!(sh.value(&r("A1")), &Value::Number(1440.0));
        assert_eq!(sh.raw(&r("A1")), formula);
    }
    sh.set_raw(&r("A1"), r#"=IFERROR(__xludf.DUMMYFUNCTION("...");"1440")"#);
    assert_eq!(sh.value(&r("A1")), &Value::Text("1440".into()));
}

#[test]
fn iserror_returns_boolean_for_errors_without_propagating_them() {
    let mut sh = Sheet::new();
    for (formula, expected) in [
        ("=ISERROR(1/0)", true),
        ("=ISERROR(UNKNOWN())", true),
        ("=ISERROR(#REF!)", true),
        ("=ISERROR(42)", false),
        ("=ISERROR(FALSE)", false),
        (r##"=ISERROR("#ERR!")"##, false),
        ("=ISERROR(Z99)", false),
        ("=ISERROR(IFERROR(1/0;42))", false),
    ] {
        sh.set_raw(&r("A1"), formula);
        assert_eq!(sh.value(&r("A1")), &Value::Bool(expected), "{formula}");
    }
}

#[test]
fn iferror_handles_real_google_sheets_query_wrapper() {
    let formula = r###"=IFERROR(__xludf.DUMMYFUNCTION("IF(B2<>"""", VLOOKUP(B2, QUERY('Поставка'!$A:$D,""SELECT B, MAX(A), MAX(D) WHERE A <= date '"" & TEXT(A2, ""yyyy-mm-dd"") & ""' GROUP BY B""), 3, FALSE), """")");1380.0)"###;
    rustsheet::formula::parse_formula(&formula[1..]).expect("escaped quotes must parse");
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), formula);
    assert_eq!(sh.value(&r("A1")), &Value::Number(1380.0));
    assert_eq!(sh.raw(&r("A1")), formula);
}

#[test]
fn match_iferror_arrayformula_finds_existing_or_first_genuinely_blank_row() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "header");
    sh.set_raw(&r("A2"), "needle");
    sh.set_raw(&r("A3"), r#"="""#);
    sh.set_style(&r("A4"), Some(rustsheet::model::Style::default()));
    sh.set_raw(&r("L123"), "NEEDLE");
    let formula = "=IFERROR(MATCH(L123;$A:$A;0);MATCH(TRUE;ARRAYFORMULA(ISBLANK(A1:A10511));0))";
    sh.set_raw(&r("M123"), formula);
    assert_eq!(sh.value(&r("M123")), &Value::Number(2.0));
    sh.set_raw(&r("L123"), "missing");
    assert_eq!(sh.value(&r("M123")), &Value::Number(4.0));
    sh.set_raw(&r("A4"), "filled");
    assert_eq!(sh.value(&r("M123")), &Value::Number(5.0));
    sh.set_raw(&r("A4"), "missing");
    assert_eq!(sh.value(&r("M123")), &Value::Number(4.0));
    sh.set_raw(&r("M123"), "=MATCH(TRUE;ISBLANK(A1:A10511);0)");
    assert_eq!(sh.value(&r("M123")), &Value::Number(5.0));
}

#[test]
fn match_exact_numeric_text_bool_wildcards_and_approximate_modes() {
    let mut sh = Sheet::new();
    for (cell, raw) in [
        ("A1", "1"),
        ("A2", "3"),
        ("A3", "3"),
        ("A4", "5"),
        ("B1", "5"),
        ("C1", "3"),
        ("D1", "1"),
        ("E1", "Alpha"),
        ("E2", "beta"),
        ("E3", "FALSE"),
    ] {
        sh.set_raw(&r(cell), raw);
    }
    for (formula, expected) in [
        ("=MATCH(3;A1:A4;0)", "2"),
        ("=MATCH(4;A1:A4)", "3"),
        ("=MATCH(4;B1:D1;-1)", "1"),
        ("=MATCH(1;B1:D1;0)", "3"),
        (r#"=MATCH("ALPHA";E1:E3;0)"#, "1"),
        (r#"=MATCH("b*";E1:E3;0)"#, "2"),
        ("=MATCH(FALSE;E1:E3;0)", "3"),
        (r#"=MATCH("3";A1:A4;0)"#, "#N/A"),
        ("=MATCH(7;A1:A4;0)", "#N/A"),
        ("=MATCH(0;A1:A4;1)", "#N/A"),
        ("=MATCH(7;B1:D1;-1)", "#N/A"),
        ("=MATCH(1;A1:B2;0)", "#N/A"),
        ("=MATCH(1/0;A1:A4;0)", "#DIV/0!"),
    ] {
        sh.set_raw(&r("G1"), formula);
        assert_eq!(sh.value(&r("G1")).display(), expected, "{formula}");
    }
}

#[test]
fn isblank_checks_contents_not_evaluated_empty_strings() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), r#"="""#);
    sh.set_raw(&r("A2"), "=1/0");
    sh.set_raw(&r("A3"), "=Z99");
    for (formula, expected) in [
        ("=ISBLANK(A1)", false),
        ("=ISBLANK(A2)", false),
        ("=ISBLANK(A3)", false),
        ("=ISBLANK(A4)", true),
        (r#"=ISBLANK("")"#, false),
        ("=ISBLANK(1/0)", false),
    ] {
        sh.set_raw(&r("G1"), formula);
        assert_eq!(sh.value(&r("G1")), &Value::Bool(expected), "{formula}");
    }
    sh.set_raw(&r("G1"), "=MATCH(TRUE;ARRAYFORMULA(ISBLANK(A1:A4));0)");
    assert_eq!(sh.value(&r("G1")), &Value::Number(4.0));
    sh.set_raw(&r("A4"), "0");
    assert_eq!(sh.value(&r("G1")).display(), "#N/A");
}

#[test]
fn whole_columns_work_with_lookups_aggregates_and_external_sheets() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "4");
    sh.set_raw(&r("A100"), "8");
    sh.set_raw(&r("B100"), "returned");
    for (formula, expected) in [
        ("=MATCH(8;$A:$A;0)", "100"),
        ("=SUM(A:A)", "12"),
        ("=COUNTIF(A:A;8)", "1"),
        ("=VLOOKUP(8;A:B;2;FALSE)", "returned"),
    ] {
        sh.set_raw(&r("G1"), formula);
        assert_eq!(sh.value(&r("G1")).display(), expected, "{formula}");
    }
    let mut other = Sheet::new();
    other.set_extern("Other", &[("Data", &sh)]);
    other.set_raw(&r("A1"), "=MATCH(8;Data!$A:$A;0)");
    assert_eq!(other.value(&r("A1")), &Value::Number(100.0));
}

#[test]
fn match_and_blank_helpers_reject_invalid_arity_and_modes() {
    let mut sh = Sheet::new();
    for formula in [
        "=MATCH()",
        "=MATCH(1)",
        "=MATCH(1;A1:A2;0;1)",
        "=MATCH(1;A1:A2;2)",
        "=ISBLANK()",
        "=ISBLANK(A1;A2)",
        "=ARRAYFORMULA()",
        "=ARRAYFORMULA(1;2)",
        "=MATCH(TRUE;ARRAYFORMULA(ISBLANK(A1:A2);1);0)",
    ] {
        sh.set_raw(&r("G1"), formula);
        assert_eq!(sh.value(&r("G1")).display(), "#ERR!", "{formula}");
    }
}

#[test]
fn match_first_blank_search_returns_na_when_all_10511_cells_are_filled() {
    let mut sh = Sheet::new();
    for row in 0..10511 {
        sh.set_raw_bulk(&CellRef { col: 0, row }, "filled");
    }
    sh.set_raw_bulk(&r("L123"), "missing");
    sh.set_raw_bulk(
        &r("M123"),
        "=IFERROR(MATCH(L123;$A:$A;0);MATCH(TRUE;ARRAYFORMULA(ISBLANK(A1:A10511));0))",
    );
    sh.finish_bulk();
    assert_eq!(sh.value(&r("M123")).display(), "#N/A");
    sh.set_raw(&r("A10511"), "");
    assert_eq!(sh.value(&r("M123")), &Value::Number(10511.0));
}

#[test]
fn roundup_and_rounddown_follow_sign_digits_and_half_cases() {
    let mut sh = Sheet::new();
    for (args, up, down) in [
        ("2.5;0", 3.0, 2.0),
        ("-2.5;0", -3.0, -2.0),
        ("2.1;0", 3.0, 2.0),
        ("-2.1;0", -3.0, -2.0),
        ("1.234;2", 1.24, 1.23),
        ("-1.234;2", -1.24, -1.23),
        ("1.25;1", 1.3, 1.2),
        ("-1.25;1", -1.3, -1.2),
        ("1234;-2", 1300.0, 1200.0),
        ("-1234;-2", -1300.0, -1200.0),
        ("1250;-2", 1300.0, 1200.0),
        ("-1250;-2", -1300.0, -1200.0),
        ("12.34;1.9", 12.4, 12.3),
        ("1234;-2.9", 1300.0, 1200.0),
        ("2.5;0.9", 3.0, 2.0),
        ("-2.5;-0.9", -3.0, -2.0),
        ("2.5", 3.0, 2.0),
        ("-2.5", -3.0, -2.0),
        ("2.5;", 3.0, 2.0),
        ("2;2", 2.0, 2.0),
        ("0;-2", 0.0, 0.0),
        ("0;1000", 0.0, 0.0),
    ] {
        for (name, expected) in [("ROUNDUP", up), ("ROUNDDOWN", down)] {
            let formula = format!("={name}({args})");
            sh.set_raw(&r("A1"), &formula);
            assert!(
                (num(&sh, "A1") - expected).abs() < 1e-12,
                "{formula}: {}",
                num(&sh, "A1")
            );
        }
    }
}

#[test]
fn directional_rounding_large_positive_digits_leave_numbers_unchanged() {
    let mut sh = Sheet::new();
    for name in ["ROUNDUP", "ROUNDDOWN"] {
        for (args, expected) in [
            ("1.23456789;100", 1.23456789),
            ("-1.23456789;1000", -1.23456789),
            ("42;1e20", 42.0),
            ("1e308;2", 1e308),
        ] {
            let formula = format!("={name}({args})");
            sh.set_raw(&r("A1"), &formula);
            assert_eq!(num(&sh, "A1"), expected, "{formula}");
        }
    }
}

#[test]
fn directional_rounding_matches_round_coercion_and_error_propagation() {
    let mut sh = Sheet::new();
    for name in ["ROUNDUP", "ROUNDDOWN"] {
        for (args, expected) in [
            ("TRUE;FALSE", "1"),
            ("Z99;0", "0"),
            (r#""text";2"#, "#ERR!"),
            (r#"2;"text""#, "#ERR!"),
            (r#""2.5";0"#, "#ERR!"),
            ("1/0;0", "#DIV/0!"),
            ("2;1/0", "#DIV/0!"),
            ("0;UNKNOWN()", "#NAME?"),
        ] {
            let formula = format!("={name}({args})");
            sh.set_raw(&r("A1"), &formula);
            assert_eq!(sh.value(&r("A1")).display(), expected, "{formula}");
        }
    }
}

#[test]
fn directional_rounding_rejects_invalid_arity() {
    let mut sh = Sheet::new();
    for name in ["ROUNDUP", "ROUNDDOWN"] {
        for args in ["", "1;2;3"] {
            let formula = format!("={name}({args})");
            sh.set_raw(&r("A1"), &formula);
            assert_eq!(sh.value(&r("A1")).display(), "#ERR!", "{formula}");
        }
    }
}

#[test]
fn int_floors_both_signs_instead_of_truncating() {
    let mut sh = Sheet::new();
    for (arg, expected) in [
        ("2.9", 2.0),
        ("-2.1", -3.0),
        ("2", 2.0),
        ("-2", -2.0),
        ("0", 0.0),
        ("-0.1", -1.0),
        ("TRUE", 1.0),
        ("Z99", 0.0),
    ] {
        let formula = format!("=INT({arg})");
        sh.set_raw(&r("A1"), &formula);
        assert_eq!(num(&sh, "A1"), expected, "{formula}");
    }
}

#[test]
fn ceiling_and_floor_round_to_significance_magnitude() {
    let mut sh = Sheet::new();
    for (args, ceiling, floor) in [
        ("2.1;1", 3.0, 2.0),
        ("-2.1;1", -3.0, -2.0),
        ("2.1;-1", 3.0, 2.0),
        ("-2.1;-1", -3.0, -2.0),
        ("5;2", 6.0, 4.0),
        ("-5;2", -6.0, -4.0),
        ("1.1;0.25", 1.25, 1.0),
        ("-1.1;0.25", -1.25, -1.0),
        ("1.1;-0.25", 1.25, 1.0),
        ("-1.1;-0.25", -1.25, -1.0),
        ("1.25;0.25", 1.25, 1.25),
        ("-1.25;0.25", -1.25, -1.25),
        ("0;0.25", 0.0, 0.0),
        ("0;-0.25", 0.0, 0.0),
        ("0.1;2", 2.0, 0.0),
        ("-0.1;2", -2.0, 0.0),
        ("1234;100", 1300.0, 1200.0),
        ("TRUE;TRUE", 1.0, 1.0),
    ] {
        for (name, expected) in [("CEILING", ceiling), ("FLOOR", floor)] {
            let formula = format!("={name}({args})");
            sh.set_raw(&r("A1"), &formula);
            assert_eq!(num(&sh, "A1"), expected, "{formula}");
        }
    }
}

#[test]
fn int_multiple_rounding_target_formula_evaluates_and_recalculates() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("D3"), "5");
    sh.set_raw(&r("E3"), "0");
    sh.set_raw(&r("H1"), "1");
    let formula = "=-INT(-$D3*(1+E3)/$H$1)*$H$1";
    sh.set_raw(&r("F3"), formula);
    assert_eq!(num(&sh, "F3"), 5.0);
    assert_eq!(sh.raw(&r("F3")), formula);
    sh.set_raw(&r("D3"), "5.1");
    assert_eq!(num(&sh, "F3"), 6.0);
    sh.set_raw(&r("H1"), "0.25");
    assert_eq!(num(&sh, "F3"), 5.25);
}

#[test]
fn int_and_multiple_rounding_validate_arguments_and_propagate_errors() {
    let mut sh = Sheet::new();
    for formula in [
        "=INT()",
        "=INT(1;2)",
        r#"=INT("text")"#,
        r#"=INT("2.9")"#,
        "=CEILING()",
        "=CEILING(1)",
        "=CEILING(1;2;3)",
        "=FLOOR()",
        "=FLOOR(1)",
        "=FLOOR(1;2;3)",
        r#"=CEILING("text";1)"#,
        r#"=FLOOR(1;"text")"#,
        "=CEILING(1;0)",
        "=FLOOR(-1;0)",
        "=CEILING(0;0)",
        "=FLOOR(0;0)",
    ] {
        sh.set_raw(&r("A1"), formula);
        assert_eq!(sh.value(&r("A1")).display(), "#ERR!", "{formula}");
    }
    for formula in [
        "=INT(1/0)",
        "=CEILING(1/0;1)",
        "=CEILING(1;1/0)",
        "=FLOOR(1/0;1)",
        "=FLOOR(1;1/0)",
    ] {
        sh.set_raw(&r("A1"), formula);
        assert_eq!(sh.value(&r("A1")).display(), "#DIV/0!", "{formula}");
    }
}

#[test]
fn concat_operator_uses_display_strings_and_recalculates() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "hello");
    for (formula, expected) in [
        (r#"="a"&"b""#, "ab"),
        (r#"=A1&"*""#, "hello*"),
        ("=1&2", "12"),
        (r#"=Z99&"x""#, "x"),
        (r#"="a"&"b"&"c""#, "abc"),
        ("=TRUE&FALSE", "TRUEFALSE"),
        (r#"=DATE(2024;1;5)&"!""#, "2024-01-05!"),
        (r#"="Поставка"&" & "&A1"#, "Поставка & hello"),
        (r#"="He said ""yes"""&"!""#, "He said \"yes\"!"),
    ] {
        sh.set_raw(&r("D1"), formula);
        assert_eq!(
            sh.value(&r("D1")),
            &Value::Text(expected.into()),
            "{formula}"
        );
    }
    sh.set_raw(&r("D1"), r#"=A1&"*""#);
    sh.set_raw(&r("A1"), "updated");
    assert_eq!(sh.value(&r("D1")), &Value::Text("updated*".into()));
}

#[test]
fn concat_operator_binds_after_arithmetic_and_before_comparisons() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "prefix");
    sh.set_raw(&r("B1"), "2");
    sh.set_raw(&r("C1"), "3");
    sh.set_raw(&r("D1"), "=A1&B1+C1");
    assert_eq!(sh.value(&r("D1")), &Value::Text("prefix5".into()));
    sh.set_raw(&r("D1"), r#"=A1&B1+C1="prefix5""#);
    assert_eq!(sh.value(&r("D1")), &Value::Bool(true));
    sh.set_raw(&r("D1"), "=1+2&3-1");
    assert_eq!(sh.value(&r("D1")), &Value::Text("32".into()));
}

#[test]
fn concat_operator_propagates_first_error_instead_of_stringifying() {
    let mut sh = Sheet::new();
    for (formula, expected) in [
        ("=1/0&UNKNOWN()", "#DIV/0!"),
        ("=UNKNOWN()&1/0", "#NAME?"),
        (r#"="x"&(1/0)"#, "#DIV/0!"),
        (r#"="Поставка"&#REF!"#, "#REF!"),
        (r#"=IFERROR("x"&(1/0);"fallback")"#, "fallback"),
    ] {
        sh.set_raw(&r("A1"), formula);
        assert_eq!(sh.value(&r("A1")).display(), expected, "{formula}");
    }
}

#[test]
fn vlookup_concat_wildcard_lookup_returns_first_matching_row() {
    let mut sh = Sheet::new();
    for (cell, raw) in [
        ("O63", "AB"),
        ("A1", "other"),
        ("C1", "1"),
        ("A2", "AB-123"),
        ("C2", "42"),
        ("A3", "AB-456"),
        ("C3", "99"),
    ] {
        sh.set_raw(&r(cell), raw);
    }
    let formula = r#"=VLOOKUP(O63&"*";A1:C3;3;FALSE)"#;
    sh.set_raw(&r("P63"), formula);
    assert_eq!(num(&sh, "P63"), 42.0);
    sh.set_raw(&r("O63"), "other");
    assert_eq!(num(&sh, "P63"), 1.0);
    sh.set_raw(&r("O63"), "missing");
    assert_eq!(sh.value(&r("P63")).display(), "#N/A");
}

#[test]
fn row_height_overrides_are_sparse_and_validate_sizes() {
    let mut sheet = Sheet::new();
    let default = rustsheet::model::ROW_H_PX;
    assert_eq!(sheet.row_height(0), default);
    assert_eq!(sheet.row_height(999999), default);
    assert!(sheet.row_heights().is_empty());
    assert!(sheet.set_row_height(7, 72.5));
    assert_eq!(sheet.row_height(7), 72.5);
    assert_eq!(sheet.row_height(8), default);
    assert_eq!(sheet.clone().row_height(7), 72.5);
    assert!(!sheet.set_row_height(7, 72.5));
    for height in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert!(!sheet.set_row_height(7, height));
        assert_eq!(sheet.row_height(7), 72.5);
    }
    assert!(!sheet.set_row_height(1_048_576, 40.0));
    assert!(sheet.set_row_height(7, default));
    assert!(sheet.row_heights().is_empty());
    assert!(sheet.set_row_height(8, 1000.0));
    assert_eq!(sheet.row_height(8), rustsheet::model::MAX_ROW_H_PX);
    assert_eq!(sheet.max_row(), 0);
    assert_eq!(sheet.iter_cells().count(), 0);
}

#[test]
fn row_heights_follow_insert_delete_rows_but_not_columns() {
    let mut sheet = Sheet::new();
    sheet.set_row_height(2, 80.0);
    sheet.set_row_height(4, 100.0);
    sheet.insert_row(2);
    assert_eq!(sheet.row_height(2), rustsheet::model::ROW_H_PX);
    assert_eq!(sheet.row_height(3), 80.0);
    assert_eq!(sheet.row_height(5), 100.0);
    sheet.delete_row(3);
    assert_eq!(sheet.row_height(3), rustsheet::model::ROW_H_PX);
    assert_eq!(sheet.row_height(4), 100.0);
    sheet.insert_col(0);
    sheet.delete_col(0);
    assert_eq!(sheet.row_height(4), 100.0);
    assert_eq!(sheet.row_heights().len(), 1);
}

#[test]
fn merge_stashes_and_unmerge_restores_covered_raws() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "head");
    sh.set_raw(&r("B1"), "5");
    sh.set_raw(&r("A2"), "=B1*2");
    assert_eq!(num(&sh, "A2"), 10.0);

    // merge A1:B1 — B1's raw leaves the value graph
    sh.merge(0, 1, 0, 0).unwrap();
    assert!(sh.is_covered(&r("B1")));
    assert!(!sh.is_covered(&r("A1")));
    assert_eq!(sh.merged_anchor(&r("B1")), r("A1"));
    assert_eq!(sh.merged_anchor(&r("A1")), r("A1")); // identity off-merge
    assert_eq!(sh.merge_span(&r("A1")), Some((2, 1)));
    assert_eq!(sh.raw(&r("B1")), "");
    // the dependent formula sees B1 as Empty -> 0*2
    assert_eq!(num(&sh, "A2"), 0.0);
    assert_eq!(sh.iter_merges().count(), 1);

    // unmerge is lossless — the stash writes back
    assert!(sh.unmerge(&r("A1")));
    assert_eq!(sh.raw(&r("B1")), "5");
    assert_eq!(num(&sh, "A2"), 10.0);
    assert!(!sh.is_covered(&r("B1")));
    assert!(!sh.unmerge(&r("A1"))); // second call is a no-op
}

#[test]
fn merge_rejects_bad_ranges() {
    let mut sh = Sheet::new();
    // 1x1 is not a merge
    assert!(sh.merge(0, 0, 0, 0).is_err());
    // past the xlsx edge
    assert!(sh.merge(16383, 16384, 0, 0).is_err());
    assert!(sh.merge(0, 0, 1_048_575, 1_048_576).is_err());
    // overlapping an existing merge fails either way
    sh.merge(0, 2, 0, 1).unwrap();
    assert!(sh.merge(1, 3, 0, 1).is_err()); // shares B1:C2
    assert!(sh.merge(0, 2, 0, 1).is_err()); // identical rect
    assert!(sh.merge(0, 0, 0, 0).is_err()); // inside it
    // touching but not overlapping is fine
    sh.merge(3, 4, 0, 1).unwrap();
    assert_eq!(sh.iter_merges().count(), 2);
}

#[test]
fn merges_shift_with_insert_and_delete() {
    let mut sh = Sheet::new();
    sh.merge(1, 3, 1, 2).unwrap(); // B2:D3
    // insert a row above the merge -> whole span moves down
    sh.insert_row(0);
    assert_eq!(sh.merge_span(&r("B3")), Some((3, 2)));
    assert!(sh.is_covered(&r("D4")));
    // insert INSIDE the row span -> the merge grows like Excel
    // (inserting at the top edge would just shift it again)
    sh.insert_row(3);
    assert_eq!(sh.merge_span(&r("B3")), Some((3, 3)));
    assert!(sh.is_covered(&r("D5")));
    // deleting the anchor row shrinks the merge from the top
    sh.delete_row(2);
    assert_eq!(sh.merge_span(&r("B3")), Some((3, 2)));
    // down to one row it's still a merge (3x1), deleting it drops it
    sh.delete_row(2);
    assert_eq!(sh.merge_span(&r("B3")), Some((3, 1)));
    sh.delete_row(2);
    assert_eq!(sh.merge_span(&r("B3")), None);
    assert!(sh.iter_merges().next().is_none());
    // column ops work the same way
    sh.merge(1, 3, 5, 6).unwrap();
    sh.insert_col(2); // inside the col span -> grow
    assert_eq!(sh.merge_span(&r("B6")), Some((4, 2)));
    sh.delete_col(0); // before the span -> shift
    assert_eq!(sh.merge_span(&r("A6")), Some((4, 2)));
}

#[test]
fn covered_cells_keep_style_and_block_of_their_own() {
    use rustsheet::model::Style;
    let mut sh = Sheet::new();
    sh.set_raw(&r("B1"), "x");
    sh.set_style(
        &r("B1"),
        Some(Style {
            bold: true,
            ..Default::default()
        }),
    );
    sh.merge(0, 1, 0, 0).unwrap();
    // covered cell keeps its map entry + style; only the raw hid
    assert!(sh.cell(&r("B1")).is_some());
    assert!(sh.cell_style(&r("B1")).unwrap().bold);
    sh.unmerge(&r("A1"));
    assert_eq!(sh.raw(&r("B1")), "x");
}

#[test]
fn sel_stats_excel_semantics() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "10");
    sh.set_raw(&r("A2"), "hello");
    sh.set_raw(&r("A3"), "=A1*2");
    sh.set_raw(&r("A4"), "2026-12-03");
    sh.set_raw(&r("A5"), "TRUE"); // bool: Count only, like Excel's SUM
    sh.set_raw(&r("B1"), "30");
    let st = sh.sel_stats(&[(0, 0, 0, 4)]);
    assert_eq!(st.count, 5); // every non-empty cell
    // numbers + dates feed Sum/Avg; text and bools don't
    assert_eq!(st.nums, 3);
    let date_serial = match sh.value(&r("A4")) {
        Value::Date(d) => *d as f64,
        v => panic!("expected date, got {}", v.display()),
    };
    assert_eq!(st.sum, 10.0 + 20.0 + date_serial);
    assert_eq!(st.avg(), st.sum / st.nums as f64);
    // a selection over only text counts but sums nothing
    let st = sh.sel_stats(&[(0, 0, 1, 1)]);
    assert_eq!(st.count, 1);
    assert_eq!(st.nums, 0);
    // empty selection / empty rects -> zeros
    assert_eq!(sh.sel_stats(&[(5, 9, 5, 9)]).count, 0);
    assert_eq!(sh.sel_stats(&[]).count, 0);
}

#[test]
fn sel_stats_skips_covered_merge_cells() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "1");
    sh.set_raw(&r("B1"), "2");
    sh.set_raw(&r("A2"), "3");
    sh.set_raw(&r("B2"), "4");
    sh.merge(0, 1, 0, 1).unwrap();
    // only the anchor reports; covered members can't double-count
    let st = sh.sel_stats(&[(0, 1, 0, 1)]);
    assert_eq!(st.count, 1);
    assert_eq!(st.sum, 1.0);
    // content written under a merge stays hidden from stats too
    sh.set_raw(&r("B2"), "9");
    let st = sh.sel_stats(&[(0, 1, 0, 1)]);
    assert_eq!(st.count, 1);
    assert_eq!(st.sum, 1.0);
    // unmerge restores the covered cells' contribution — the stash
    // wins over content written while covered (engine semantics)
    sh.unmerge(&r("A1"));
    let st = sh.sel_stats(&[(0, 1, 0, 1)]);
    assert_eq!(st.count, 4);
    assert_eq!(st.sum, 1.0 + 2.0 + 3.0 + 4.0);
}

#[test]
fn sel_stats_multi_rect_dedupes_and_bulk_falls_back_to_raw() {
    let mut sh = Sheet::new();
    sh.set_raw_bulk(&r("A1"), "7");
    sh.set_raw_bulk(&r("A2"), "x");
    // pre-finish_bulk the cached value is still Empty — raw text
    // gets interpreted with the typing rules instead
    let st = sh.sel_stats(&[(0, 0, 0, 1)]);
    assert_eq!(st.count, 2);
    assert_eq!(st.nums, 1);
    assert_eq!(st.sum, 7.0);
    sh.finish_bulk();
    // overlapping rects can't double-count a cell
    let st = sh.sel_stats(&[(0, 0, 0, 1), (0, 1, 0, 0)]);
    assert_eq!(st.count, 2);
    assert_eq!(st.sum, 7.0);
}

#[test]
fn line_style_chain_precedence() {
    use rustsheet::model::Style;
    let mut sh = Sheet::new();
    let col = Style {
        fill_color: Some([1, 0, 0]),
        font_size: Some(12.0),
        ..Default::default()
    };
    let row = Style {
        bold: true,
        fill_color: Some([0, 1, 0]),
        ..Default::default()
    };
    let cell = Style {
        text_color: Some([0, 0, 1]),
        ..Default::default()
    };
    sh.set_col_style(2, Some(col));
    sh.set_row_style(4, Some(row));
    sh.set_style(&r("C5"), Some(cell));
    // per-field merge: cell's text_color, row's bold+fill (over col),
    // col's font_size — Excel's cell > row > column precedence
    let s = sh.style(&r("C5")).unwrap();
    assert_eq!(s.text_color, Some([0, 0, 1]));
    assert!(s.bold);
    assert_eq!(s.fill_color, Some([0, 1, 0]));
    assert_eq!(s.font_size, Some(12.0));
    // resolution doesn't flatten records — the cell keeps its own
    assert_eq!(sh.cell_style(&r("C5")), Some(&cell));
    // col alone on a different row, row alone on a different col
    assert_eq!(sh.style(&r("C1")).unwrap().fill_color, Some([1, 0, 0]));
    let s = sh.style(&r("A5")).unwrap();
    assert!(s.bold && s.fill_color == Some([0, 1, 0]));
    // untouched cell: no layer, no style
    assert_eq!(sh.style(&r("Z9")), None);
}

#[test]
fn line_style_late_cells_inherit() {
    use rustsheet::model::Style;
    // cells typed AFTER a line format inherit through the chain — the
    // records are defaults, not per-cell materialization
    let mut sh = Sheet::new();
    sh.set_col_style(
        0,
        Some(Style {
            bold: true,
            ..Default::default()
        }),
    );
    sh.set_row_style(
        0,
        Some(Style {
            italic: true,
            ..Default::default()
        }),
    );
    sh.set_raw(&r("A1"), "new");
    let s = sh.style(&r("A1")).unwrap();
    assert!(s.bold && s.italic);
    assert_eq!(sh.cell_style(&r("A1")), None);
    // removing the col record leaves the row's contribution
    sh.set_col_style(0, None);
    let s = sh.style(&r("A1")).unwrap();
    assert!(s.italic && !s.bold);
    sh.set_row_style(0, None);
    assert_eq!(sh.style(&r("A1")), None);
}

#[test]
fn line_style_bounds_and_noops() {
    use rustsheet::model::Style;
    let mut sh = Sheet::new();
    assert!(!sh.set_col_style(16384, Some(Style::default())));
    assert!(!sh.set_row_style(1_048_576, Some(Style::default())));
    assert!(!sh.set_col_style(5, None));
    assert!(sh.set_col_style(5, Some(Style::default())));
    assert!(!sh.set_col_style(5, Some(Style::default())));
}

#[test]
fn line_styles_remap_on_grid_ops() {
    use rustsheet::model::Style;
    let mut sh = Sheet::new();
    let bold = Style {
        bold: true,
        ..Default::default()
    };
    let ital = Style {
        italic: true,
        ..Default::default()
    };
    sh.set_col_style(1, Some(bold));
    sh.set_col_style(3, Some(ital));
    sh.set_row_style(2, Some(bold));
    // insert before them shifts the records; other axis untouched
    sh.insert_col(0);
    assert!(sh.col_style(2).is_some_and(|s| s.bold));
    assert!(sh.col_style(4).is_some_and(|s| s.italic));
    assert!(sh.col_style(1).is_none());
    assert!(sh.row_style(2).is_some_and(|s| s.bold));
    // deleting the shifted col drops its record
    sh.delete_col(2);
    assert!(sh.col_style(2).is_none());
    assert!(sh.col_style(3).is_some_and(|s| s.italic));
    // rows remap on row ops; the col records don't move
    sh.insert_row(0);
    assert!(sh.row_style(3).is_some_and(|s| s.bold));
    assert!(sh.row_style(2).is_none());
    assert!(sh.col_style(3).is_some_and(|s| s.italic));
    sh.delete_row(3);
    assert!(sh.row_style(3).is_none());
}
