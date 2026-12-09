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
