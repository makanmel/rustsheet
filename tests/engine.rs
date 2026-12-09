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
    assert!(sh.style(&r("A1")).is_some());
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
