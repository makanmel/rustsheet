use rustsheet::engine::Sheet;
use rustsheet::model::CellRef;
use rustsheet::undo::UndoStack;

fn r(s: &str) -> CellRef {
    s.parse().unwrap()
}

#[test]
fn undo_redo_edits() {
    let mut sh = Sheet::new();
    let mut ws = Vec::<f32>::new();
    let mut undo = UndoStack::new();
    undo.record(&mut sh, &r("A1"), "1");
    undo.record(&mut sh, &r("A1"), "2");
    undo.record(&mut sh, &r("B1"), "5");

    assert_eq!(sh.raw(&r("A1")), "2");
    assert!(undo.undo(&mut sh, &mut ws));
    assert_eq!(sh.raw(&r("B1")), "");
    assert!(undo.undo(&mut sh, &mut ws));
    assert_eq!(sh.raw(&r("A1")), "1");
    assert!(undo.undo(&mut sh, &mut ws));
    assert_eq!(sh.raw(&r("A1")), "");
    assert!(!undo.undo(&mut sh, &mut ws)); // empty

    assert!(undo.redo(&mut sh, &mut ws));
    assert_eq!(sh.raw(&r("A1")), "1");
    assert!(undo.redo(&mut sh, &mut ws));
    assert!(undo.redo(&mut sh, &mut ws));
    assert_eq!(sh.raw(&r("B1")), "5");
    assert!(!undo.redo(&mut sh, &mut ws));
}

#[test]
fn new_edit_clears_redo() {
    let mut sh = Sheet::new();
    let mut ws = Vec::<f32>::new();
    let mut undo = UndoStack::new();
    undo.record(&mut sh, &r("A1"), "1");
    assert!(undo.undo(&mut sh, &mut ws));
    undo.record(&mut sh, &r("A1"), "9");
    assert!(!undo.redo(&mut sh, &mut ws));
    assert_eq!(sh.raw(&r("A1")), "9");
}

#[test]
fn undo_recalculates() {
    let mut sh = Sheet::new();
    let mut undo = UndoStack::new();
    undo.record(&mut sh, &r("A1"), "1");
    undo.record(&mut sh, &r("B1"), "=A1*10");
    undo.record(&mut sh, &r("A1"), "2");
    assert_eq!(
        sh.value(&r("B1")).display(),
        "20",
        "formula must recalc after edit"
    );
    undo.undo(&mut sh, &mut Vec::new()); // A1 back to 1
    assert_eq!(sh.value(&r("B1")).display(), "10");
}

#[test]
fn clear_history() {
    let mut sh = Sheet::new();
    let mut undo = UndoStack::new();
    undo.record(&mut sh, &r("A1"), "1");
    undo.clear();
    assert!(!undo.undo(&mut sh, &mut Vec::new()));
    assert!(!undo.redo(&mut sh, &mut Vec::new()));
}

#[test]
fn undo_column_width() {
    let mut sh = Sheet::new();
    let mut ws = vec![90.0, 90.0];
    let mut undo = UndoStack::new();
    assert!(!undo.record_width(1, 90.0, 90.0)); // no-op
    assert!(undo.record_width(1, 90.0, 140.0));
    ws[1] = 140.0;

    assert!(undo.undo(&mut sh, &mut ws));
    assert_eq!(ws[1], 90.0);
    assert!(undo.redo(&mut sh, &mut ws));
    assert_eq!(ws[1], 140.0);
}

#[test]
fn row_height_batch_undo_redo_restores_defaults_in_one_step() {
    let mut sheet = Sheet::new();
    let mut undo = UndoStack::new();
    undo.begin_batch();
    assert!(undo.record_height(&mut sheet, 1, 80.0));
    assert!(undo.record_height(&mut sheet, 2, 56.5));
    assert!(!undo.record_height(&mut sheet, 2, 56.5));
    undo.end_batch();
    assert_eq!(sheet.row_height(1), 80.0);
    assert_eq!(sheet.row_height(2), 56.5);
    assert!(undo.undo(&mut sheet, &mut []));
    assert!(!undo.can_undo());
    assert!(sheet.row_heights().is_empty());
    assert!(undo.redo(&mut sheet, &mut []));
    assert_eq!(sheet.row_height(1), 80.0);
    assert_eq!(sheet.row_height(2), 56.5);
    assert!(!undo.can_redo());
    undo.begin_batch();
    assert!(!undo.record_height(&mut sheet, 1, 80.0));
    assert!(!undo.record_height(&mut sheet, 1, f32::NAN));
    undo.end_batch();
    assert!(undo.undo(&mut sheet, &mut []));
    assert!(sheet.row_heights().is_empty());
    assert!(!undo.can_undo());
}

#[test]
fn row_height_structural_undo_uses_sheet_snapshot() {
    let mut sheet = Sheet::new();
    sheet.set_row_height(2, 80.0);
    let before = sheet.clone();
    sheet.delete_row(2);
    let mut undo = UndoStack::new();
    undo.record_sheet(&before, &sheet, &[], &[]);
    assert_eq!(sheet.row_height(2), rustsheet::model::ROW_H_PX);
    assert!(undo.undo(&mut sheet, &mut []));
    assert_eq!(sheet.row_height(2), 80.0);
    assert!(undo.redo(&mut sheet, &mut []));
    assert!(sheet.row_heights().is_empty());
}

#[test]
fn style_only_undo_never_touches_raws() {
    use rustsheet::model::Style;
    let mut sheet = Sheet::new();
    let mut undo = UndoStack::new();
    // styling a raw-free cell must not create a cell entry on undo —
    // the old code ran set_raw("") which removed styled-but-empty cells
    undo.record_style(&mut sheet, &r("C3"), Some(Style::default()));
    assert!(sheet.cell(&r("C3")).is_some());
    assert!(undo.undo(&mut sheet, &mut []));
    assert!(sheet.cell(&r("C3")).is_none());
    assert!(undo.redo(&mut sheet, &mut []));
    assert!(sheet.cell(&r("C3")).is_some());

    // a style batch over real cells undoes preserving every raw —
    // and completes without re-parsing them (the bug made undo slower
    // than the apply because every cell re-ran set_raw + recalc)
    let mut undo = UndoStack::new();
    undo.record(&mut sheet, &r("A1"), "=1+1");
    undo.record(&mut sheet, &r("B2"), "hello");
    undo.begin_batch();
    for cell in [r("A1"), r("B2")] {
        undo.record_style(&mut sheet, &cell, Some(Style::default()));
    }
    undo.end_batch();
    assert!(undo.undo(&mut sheet, &mut []));
    assert_eq!(sheet.raw(&r("A1")), "=1+1");
    assert_eq!(sheet.raw(&r("B2")), "hello");
    assert!(undo.redo(&mut sheet, &mut []));
}

#[test]
fn undo_cancel_aborts_and_keeps_the_stack_consistent() {
    use std::sync::atomic::AtomicBool;
    let mut sheet = Sheet::new();
    let mut undo = UndoStack::new();
    undo.begin_batch();
    for i in 0..4 {
        undo.record(&mut sheet, &CellRef { col: 0, row: i }, &format!("v{i}"));
    }
    undo.end_batch();

    // flag already set — the batch aborts, the edit goes back on the
    // stack and the (cloned) sheet would be discarded by the job
    let cancel = AtomicBool::new(true);
    assert!(!undo.undo_cancel(&mut sheet, &mut [], &cancel));
    assert!(undo.can_undo());
    assert!(!undo.can_redo());

    // a normal undo right after still applies the whole batch
    assert!(undo.undo(&mut sheet, &mut []));
    for i in 0..4 {
        assert_eq!(sheet.raw(&CellRef { col: 0, row: i }), "");
    }

    // and redo_cancel honors a clear flag
    let cancel = AtomicBool::new(false);
    assert!(undo.redo_cancel(&mut sheet, &mut [], &cancel));
    assert_eq!(sheet.raw(&CellRef { col: 0, row: 3 }), "v3");
}
