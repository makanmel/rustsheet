use rustsheet::engine::Sheet;
use rustsheet::model::{CellRef, Style};
use rustsheet::sort::sort_range;
use rustsheet::undo::UndoStack;

fn r(text: &str) -> CellRef {
    text.parse().unwrap()
}

fn raws(sheet: &Sheet, col: u32, rows: u32) -> Vec<String> {
    (0..rows)
        .map(|row| sheet.raw(&CellRef { col, row }).to_string())
        .collect()
}

fn with_keys(keys: &[&str]) -> Sheet {
    let mut sheet = Sheet::new();
    for (row, key) in keys.iter().enumerate() {
        sheet.set_raw(
            &CellRef {
                col: 0,
                row: row as u32,
            },
            key,
        );
        sheet.set_raw(
            &CellRef {
                col: 1,
                row: row as u32,
            },
            &row.to_string(),
        );
    }
    sheet
}

#[test]
fn numeric_sort_uses_evaluated_values_not_raw_lexical_order() {
    let mut sheet = with_keys(&["10", "=2+1", "-2", "2"]);
    let mut undo = UndoStack::new();
    assert!(sort_range(&mut sheet, &mut undo, (0, 1, 0, 3), 0, false));
    assert_eq!(raws(&sheet, 0, 4), ["-2", "2", "=2+1", "10"]);
    assert_eq!(raws(&sheet, 1, 4), ["2", "3", "1", "0"]);
}

#[test]
fn text_sort_is_case_insensitive_and_stable() {
    let mut sheet = with_keys(&["Zoo", "apple", "APPLE", "Banana", "éclair", "ÉCLAIR"]);
    let mut undo = UndoStack::new();
    sort_range(&mut sheet, &mut undo, (0, 1, 0, 5), 0, false);
    assert_eq!(raws(&sheet, 1, 6), ["1", "2", "3", "0", "4", "5"]);
}

#[test]
fn mixed_types_blanks_and_errors_have_explicit_order() {
    let mut sheet = with_keys(&[
        "=1/0",
        "2024-01-01",
        "TRUE",
        "z",
        "5",
        "",
        "FALSE",
        "2023-01-01",
        "a",
        "2",
        "=UNKNOWN()",
    ]);
    let mut undo = UndoStack::new();
    sort_range(&mut sheet, &mut undo, (0, 1, 0, 10), 0, false);
    assert_eq!(
        raws(&sheet, 1, 11),
        ["9", "4", "8", "3", "6", "2", "7", "1", "5", "0", "10"]
    );
}

#[test]
fn descending_reverses_comparison_but_keeps_ties_stable() {
    let mut sheet = with_keys(&["2", "1", "2", "3"]);
    let mut undo = UndoStack::new();
    sort_range(&mut sheet, &mut undo, (0, 1, 0, 3), 0, true);
    assert_eq!(raws(&sheet, 1, 4), ["3", "0", "2", "1"]);
    let mut sheet = with_keys(&["2", "", "a", "=1/0"]);
    sort_range(&mut sheet, &mut UndoStack::new(), (0, 1, 0, 3), 0, true);
    assert_eq!(raws(&sheet, 1, 4), ["3", "1", "2", "0"]);
}

#[test]
fn blank_rows_and_empty_formula_keys_sink_on_ascending_sort() {
    let mut sheet = Sheet::new();
    sheet.set_raw(&r("A2"), "3");
    sheet.set_raw(&r("A4"), "1");
    sheet.set_raw(&r("A5"), "=Z99");
    sheet.set_raw(&r("B5"), "empty formula");
    sheet.set_raw(&r("A6"), "=LEFT(\"abc\";0)");
    sheet.set_raw(&r("B6"), "empty text");
    sort_range(&mut sheet, &mut UndoStack::new(), (0, 1, 0, 5), 0, false);
    assert_eq!(
        raws(&sheet, 0, 6),
        ["1", "3", "", "", "=Z99", "=LEFT(\"abc\";0)"]
    );
    assert_eq!(sheet.raw(&r("B6")), "empty text");
}

#[test]
fn raw_style_and_empty_cells_travel_undo_redo_and_outside_stays_put() {
    let mut sheet = Sheet::new();
    for (cell, raw) in [
        ("B2", "2"),
        ("C2", "=A1+10"),
        ("B3", "1"),
        ("C3", "text"),
        ("A1", "7"),
        ("A2", "left"),
        ("D2", "right"),
        ("B1", "above"),
        ("B4", "below"),
        ("E1", "=B2"),
    ] {
        sheet.set_raw(&r(cell), raw);
    }
    let red = Style {
        fill_color: Some([255, 0, 0]),
        ..Style::default()
    };
    let blue = Style {
        bold: true,
        ..Style::default()
    };
    sheet.set_style(&r("B2"), Some(red));
    sheet.set_style(&r("C3"), Some(blue));
    sheet.set_style(&r("D2"), Some(blue));
    let before = sheet.clone();
    let mut undo = UndoStack::new();
    assert!(sort_range(&mut sheet, &mut undo, (1, 2, 1, 2), 0, false));
    assert_eq!(sheet.raw(&r("C3")), "=A1+10");
    assert_eq!(sheet.value(&r("C3")).display(), "17");
    assert_eq!(sheet.cell_style(&r("B3")), Some(&red));
    assert_eq!(sheet.cell_style(&r("B2")), None);
    assert_eq!(sheet.cell_style(&r("C2")), Some(&blue));
    assert_eq!(sheet.cell_style(&r("C3")), None);
    for cell in ["A1", "A2", "D2", "B1", "B4", "E1"] {
        assert_eq!(sheet.raw(&r(cell)), before.raw(&r(cell)));
        assert_eq!(sheet.cell_style(&r(cell)), before.cell_style(&r(cell)));
    }
    assert_eq!(sheet.value(&r("E1")).display(), "1");
    assert!(undo.undo(&mut sheet, &mut []));
    assert!(!undo.can_undo());
    for row in 0..4 {
        for col in 0..5 {
            let cell = CellRef { col, row };
            assert_eq!(sheet.raw(&cell), before.raw(&cell));
            assert_eq!(sheet.cell_style(&cell), before.cell_style(&cell));
        }
    }
    assert!(undo.redo(&mut sheet, &mut []));
    assert_eq!(sheet.raw(&r("C3")), "=A1+10");
    assert_eq!(sheet.cell_style(&r("B3")), Some(&red));
    assert!(!undo.can_redo());
}

#[test]
fn selected_column_offset_and_style_only_blanks_are_moved() {
    let mut sheet = Sheet::new();
    for (cell, raw) in [("B2", "first"), ("C2", "2"), ("C3", "1")] {
        sheet.set_raw(&r(cell), raw);
    }
    let style = Style {
        italic: true,
        ..Style::default()
    };
    sheet.set_style(&r("B3"), Some(style));
    sort_range(&mut sheet, &mut UndoStack::new(), (2, 1, 2, 1), 1, false);
    assert_eq!(sheet.raw(&r("B2")), "");
    assert_eq!(sheet.cell_style(&r("B2")), Some(&style));
    assert_eq!(sheet.raw(&r("B3")), "first");
    assert_eq!(sheet.cell_style(&r("B3")), None);
}

#[test]
fn no_op_and_invalid_key_do_not_create_undo_records() {
    let mut sheet = with_keys(&["1", "2", "3"]);
    let mut undo = UndoStack::new();
    assert!(!sort_range(&mut sheet, &mut undo, (0, 1, 0, 2), 0, false));
    assert!(!sort_range(&mut sheet, &mut undo, (0, 1, 0, 2), 2, true));
    assert!(!sort_range(&mut sheet, &mut undo, (0, 1, 0, 0), 0, true));
    assert!(!undo.can_undo());
}

#[test]
fn formula_keys_are_snapshotted_before_any_writes() {
    let mut sheet = with_keys(&["=C1", "=C2", "=C3"]);
    sheet.set_raw(&r("C1"), "3");
    sheet.set_raw(&r("C2"), "1");
    sheet.set_raw(&r("C3"), "2");
    sort_range(&mut sheet, &mut UndoStack::new(), (0, 2, 0, 2), 0, false);
    assert_eq!(raws(&sheet, 1, 3), ["1", "2", "0"]);
    assert_eq!(raws(&sheet, 0, 3), ["=C2", "=C3", "=C1"]);
}
