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
