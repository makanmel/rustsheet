use rustsheet::csv_io;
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
fn save_preserves_formulas() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "1");
    sh.set_raw(&r("A2"), "=A1*2");
    let csv = csv_io::save_string(&sh);
    assert!(csv.contains("=A1*2"), "formula must be saved, got: {csv}");
    // reload -> recompute
    let sh2 = csv_io::load_string(&csv).unwrap();
    assert_eq!(num(&sh2, "A2"), 2.0);
    assert_eq!(sh2.raw(&r("A2")), "=A1*2");
}

#[test]
fn export_computed_flattens() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "2");
    sh.set_raw(&r("A2"), "=A1*3");
    let csv = csv_io::export_computed_string(&sh);
    let sh2 = csv_io::load_string(&csv).unwrap();
    assert_eq!(num(&sh2, "A2"), 6.0);
    assert_eq!(sh2.raw(&r("A2")), "6"); // no formula left
}

#[test]
fn quoting_and_escaping() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("A1"), "a;b");
    sh.set_raw(&r("B1"), "say \"hi\"");
    sh.set_raw(&r("C1"), "line1\nline2");
    let csv = csv_io::save_string(&sh);
    let sh2 = csv_io::load_string(&csv).unwrap();
    assert_eq!(sh2.raw(&r("A1")), "a;b");
    assert_eq!(sh2.raw(&r("B1")), "say \"hi\"");
    assert_eq!(sh2.raw(&r("C1")), "line1\nline2");
}

#[test]
fn sparse_roundtrip_positions() {
    let mut sh = Sheet::new();
    sh.set_raw(&r("C3"), "9");
    let csv = csv_io::save_string(&sh);
    let lines: Vec<&str> = csv.trim_end_matches('\n').split('\n').collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[2], ";;9");
    let sh2 = csv_io::load_string(&csv).unwrap();
    assert_eq!(num(&sh2, "C3"), 9.0);
    assert_eq!(*sh2.value(&r("A1")), Value::Empty);
}

#[test]
fn load_crlf_and_trailing() {
    let sh = csv_io::load_string("1;2\r\n3;4\r\n").unwrap();
    assert_eq!(num(&sh, "A1"), 1.0);
    assert_eq!(num(&sh, "B2"), 4.0);
}

#[test]
fn deep_dependency_chain_no_stack_overflow() {
    // the real-world freeze: a 1M-row sheet where every cell depends
    // on the one above — recalc's DFS must not overflow the stack
    let mut csv = String::with_capacity(21_000_000);
    csv.push_str("1;=A1*2\n");
    for i in 1..1_000_000u32 {
        csv.push_str(&format!("=A{i}+1;=A{}*2\n", i + 1));
    }
    let sh = csv_io::load_string(&csv).unwrap();
    assert_eq!(num(&sh, "A1000000"), 1_000_000.0);
    assert_eq!(num(&sh, "B1"), 2.0);
}
