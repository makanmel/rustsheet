use rustsheet::engine::Sheet;
use rustsheet::model::CellRef;
use rustsheet::undo::UndoStack;

fn r(s: &str) -> CellRef {
    s.parse().unwrap()
}

#[test]
fn undo_redo_edits() {
    let mut sh = Sheet::new();
    let mut undo = UndoStack::new();
    undo.record(&mut sh, &r("A1"), "1");
    undo.record(&mut sh, &r("A1"), "2");
    undo.record(&mut sh, &r("B1"), "5");

    assert_eq!(sh.raw(&r("A1")), "2");
    assert!(undo.undo(&mut sh));
    assert_eq!(sh.raw(&r("B1")), "");
    assert!(undo.undo(&mut sh));
    assert_eq!(sh.raw(&r("A1")), "1");
    assert!(undo.undo(&mut sh));
    assert_eq!(sh.raw(&r("A1")), "");
    assert!(!undo.undo(&mut sh)); // empty

    assert!(undo.redo(&mut sh));
    assert_eq!(sh.raw(&r("A1")), "1");
    assert!(undo.redo(&mut sh));
    assert!(undo.redo(&mut sh));
    assert_eq!(sh.raw(&r("B1")), "5");
    assert!(!undo.redo(&mut sh));
}

#[test]
fn new_edit_clears_redo() {
    let mut sh = Sheet::new();
    let mut undo = UndoStack::new();
    undo.record(&mut sh, &r("A1"), "1");
    assert!(undo.undo(&mut sh));
    undo.record(&mut sh, &r("A1"), "9");
    assert!(!undo.redo(&mut sh));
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
    undo.undo(&mut sh); // A1 back to 1
    assert_eq!(sh.value(&r("B1")).display(), "10");
}

#[test]
fn clear_history() {
    let mut sh = Sheet::new();
    let mut undo = UndoStack::new();
    undo.record(&mut sh, &r("A1"), "1");
    undo.clear();
    assert!(!undo.undo(&mut sh));
    assert!(!undo.redo(&mut sh));
}
