use rustsheet::engine::Sheet;
use rustsheet::find::{Search, next_hit};
use rustsheet::model::{CellRef, Style, Value};
use rustsheet::undo::UndoStack;

fn r(s: &str) -> CellRef {
    s.parse().unwrap()
}

#[test]
fn find_is_row_major_case_insensitive_and_uses_raw_text() {
    let mut sheet = Sheet::new();
    for (cell, raw) in [
        ("A3", "cat"),
        ("C1", "a CAT nap"),
        ("B2", "Cat"),
        ("A1", "=CONCAT(\"cat\";\"fish\")"),
        ("D1", "=1+2"),
    ] {
        sheet.set_raw(&r(cell), raw);
    }
    assert_eq!(
        Search::new("cAt").find_cells(&sheet),
        vec![r("A1"), r("C1"), r("B2"), r("A3")]
    );
    assert_eq!(Search::new("CONCAT").find_cells(&sheet), vec![r("A1")]);
    assert_eq!(Search::new("1+2").find_cells(&sheet), vec![r("D1")]);
    assert!(Search::new("3").find_cells(&sheet).is_empty());
    assert!(Search::new("").find_cells(&sheet).is_empty());
    assert!(Search::new("missing").find_cells(&sheet).is_empty());
}

#[test]
fn navigation_wraps_and_handles_non_hit_selection() {
    let hits = [r("B1"), r("D1"), r("A2")];
    assert_eq!(next_hit(&hits, r("B1"), false), Some(r("D1")));
    assert_eq!(next_hit(&hits, r("B1"), true), Some(r("A2")));
    assert_eq!(next_hit(&hits, r("A2"), false), Some(r("B1")));
    assert_eq!(next_hit(&hits, r("C1"), false), Some(r("D1")));
    assert_eq!(next_hit(&hits, r("C1"), true), Some(r("B1")));
    assert_eq!(next_hit(&hits, r("Z9"), false), Some(r("B1")));
    assert_eq!(next_hit(&hits, r("A1"), true), Some(r("A2")));
    assert_eq!(next_hit(&[r("B1")], r("B1"), false), Some(r("B1")));
    assert_eq!(next_hit(&[], r("A1"), false), None);
}

#[test]
fn replacement_is_literal_non_overlapping_and_unicode_safe() {
    for (query, raw, replacement, expected) in [
        ("cat", "Cat cAT cat", "$1", "$1 $1 $1"),
        ("aa", "aaaaa", "b", "bba"),
        ("a", "a", "aa", "aa"),
        ("", "abc", "x", "abc"),
        ("missing", "abc", "x", "abc"),
        ("É", "é猫 É🙂", "x", "x猫 x🙂"),
        ("İ", "猫İ🙂i\u{307}", "X", "猫X🙂X"),
        ("i", "İi", "x", "İx"),
        ("cat", "cat", "", ""),
    ] {
        assert_eq!(Search::new(query).replace_raw(raw, replacement), expected);
    }
    let mut sheet = Sheet::new();
    sheet.set_raw(&r("A1"), "É猫🙂");
    assert_eq!(Search::new("é猫").find_cells(&sheet), vec![r("A1")]);
    sheet.set_raw(&r("A1"), "İ");
    assert!(Search::new("i").find_cells(&sheet).is_empty());
}

#[test]
fn replace_all_retypes_recalculates_and_is_one_undo_step() {
    let mut sheet = Sheet::new();
    for (cell, raw) in [
        ("A1", "tag"),
        ("A2", "TAG"),
        ("B1", "=1+2"),
        ("B2", "=A1+A2"),
    ] {
        sheet.set_raw(&r(cell), raw);
    }
    sheet.set_style(&r("A1"), Some(Style::default()));
    let mut undo = UndoStack::new();
    let search = Search::new("tag");
    let hits = search.find_cells(&sheet);
    assert_eq!(search.replace_cells(&mut sheet, &mut undo, &hits, "42"), 2);
    assert_eq!(sheet.value(&r("A1")), &Value::Number(42.0));
    assert_eq!(sheet.value(&r("B2")), &Value::Number(84.0));
    assert!(sheet.cell_style(&r("A1")).is_some());
    assert!(undo.undo(&mut sheet, &mut Vec::new()));
    assert_eq!(sheet.raw(&r("A1")), "tag");
    assert_eq!(sheet.raw(&r("A2")), "TAG");
    assert!(!undo.can_undo());
    assert!(undo.redo(&mut sheet, &mut Vec::new()));
    assert_eq!(sheet.value(&r("B2")), &Value::Number(84.0));
    let search = Search::new("1+2");
    let hits = search.find_cells(&sheet);
    search.replace_cells(&mut sheet, &mut undo, &hits, "2+3");
    assert_eq!(sheet.raw(&r("B1")), "=2+3");
    assert_eq!(sheet.value(&r("B1")), &Value::Number(5.0));
}

#[test]
fn replace_can_clear_cells_or_retype_as_formula_bool_and_date() {
    let mut sheet = Sheet::new();
    let mut undo = UndoStack::new();
    for replacement in ["=2+3", "TRUE", "2026-12-09", ""] {
        sheet.set_raw(&r("A1"), "tag");
        Search::new("tag").replace_cells(&mut sheet, &mut undo, &[r("A1")], replacement);
        assert_eq!(sheet.raw(&r("A1")), replacement);
        assert_eq!(
            sheet.value(&r("A1")).display(),
            match replacement {
                "=2+3" => "5",
                other => other,
            }
        );
        assert!(undo.undo(&mut sheet, &mut Vec::new()));
        assert_eq!(sheet.raw(&r("A1")), "tag");
    }
    undo.clear();
    assert_eq!(
        Search::new("tag").replace_cells(&mut sheet, &mut undo, &[r("A1")], "tag"),
        0
    );
    assert!(!undo.can_undo());
}
