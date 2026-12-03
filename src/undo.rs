use crate::engine::Sheet;
use crate::model::CellRef;

#[derive(Debug, Clone)]
struct Edit {
    cell: CellRef,
    old_raw: String,
    new_raw: String,
}

/// Linear undo/redo stack of cell edits.
#[derive(Default, Clone)]
pub struct UndoStack {
    undo: Vec<Edit>,
    redo: Vec<Edit>,
}

impl UndoStack {
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply `new_raw` to `cell` and push the inverse onto the undo stack.
    /// Returns `true` when the cell actually changed (no-op raws return false).
    pub fn record(&mut self, sheet: &mut Sheet, cell: &CellRef, new_raw: &str) -> bool {
        let old_raw = sheet.raw(cell).to_string();
        if old_raw == new_raw.trim() {
            return false;
        }
        sheet.set_raw(cell, new_raw);
        self.undo.push(Edit {
            cell: *cell,
            old_raw,
            new_raw: new_raw.trim().to_string(),
        });
        self.redo.clear();
        true
    }

    pub fn undo(&mut self, sheet: &mut Sheet) -> bool {
        let Some(e) = self.undo.pop() else {
            return false;
        };
        sheet.set_raw(&e.cell, &e.old_raw);
        self.redo.push(e);
        true
    }

    pub fn redo(&mut self, sheet: &mut Sheet) -> bool {
        let Some(e) = self.redo.pop() else {
            return false;
        };
        sheet.set_raw(&e.cell, &e.new_raw);
        self.undo.push(e);
        true
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}
