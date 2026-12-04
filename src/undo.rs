use crate::engine::Sheet;
use crate::model::{CellRef, Style};

#[derive(Clone)]
enum Edit {
    Cell {
        cell: CellRef,
        old_raw: String,
        new_raw: String,
        /// Some((before, after)) for style-only edits
        style: Option<(Option<Style>, Option<Style>)>,
    },
    /// whole-sheet structural change (insert/delete row/col) — the cell
    /// map was rebuilt, so snapshots are the only sane inverse
    Sheet { before: Sheet, after: Sheet },
    /// several cell edits grouped as one undo step (paste, fill, delete,
    /// range restyle). Undo applies them in reverse order — a cut-paste
    /// can touch a cell twice, so last-write must restore first.
    Batch(Vec<Edit>),
}

/// Linear undo/redo stack of cell edits.
#[derive(Default, Clone)]
pub struct UndoStack {
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    /// open batch — records go here until `end_batch` seals the group
    pending: Option<Vec<Edit>>,
}

impl UndoStack {
    pub fn new() -> Self {
        Self::default()
    }

    /// Route a recorded edit into the open batch or the undo stack.
    fn push_edit(&mut self, e: Edit) {
        if let Some(p) = &mut self.pending {
            p.push(e);
        } else {
            self.undo.push(e);
        }
        self.redo.clear();
    }

    /// Group all following records into a single undo step. `end_batch`
    /// seals the group — an unsealed batch drops with the stack clone
    /// (jobs run on clones, so a panic can't leak it).
    pub fn begin_batch(&mut self) {
        self.pending = Some(Vec::new());
    }

    pub fn end_batch(&mut self) {
        if let Some(edits) = self.pending.take() {
            if !edits.is_empty() {
                self.undo.push(Edit::Batch(edits));
                self.redo.clear();
            }
        }
    }

    /// Apply `new_raw` to `cell` and push the inverse onto the undo stack.
    /// Returns `true` when the cell actually changed (no-op raws return false).
    pub fn record(&mut self, sheet: &mut Sheet, cell: &CellRef, new_raw: &str) -> bool {
        let old_raw = sheet.raw(cell).to_string();
        if old_raw == new_raw.trim() {
            return false;
        }
        sheet.set_raw(cell, new_raw);
        self.push_edit(Edit::Cell {
            cell: *cell,
            old_raw,
            new_raw: new_raw.trim().to_string(),
            style: None,
        });
        true
    }

    /// Apply `new_style` to `cell` and record the inverse for undo.
    /// Each call is one undo step — the caller commits once per user action
    /// (color popups apply on close, not per drag frame).
    pub fn record_style(
        &mut self,
        sheet: &mut Sheet,
        cell: &CellRef,
        new_style: Option<Style>,
    ) -> bool {
        let old_style = sheet.style(cell).copied();
        if old_style == new_style {
            return false;
        }
        sheet.set_style(cell, new_style);
        let raw = sheet.raw(cell).to_string();
        self.push_edit(Edit::Cell {
            cell: *cell,
            new_raw: raw.clone(),
            old_raw: raw,
            style: Some((old_style, new_style)),
        });
        true
    }

    /// Record a whole-sheet transformation (insert/delete row/col) as
    /// one undo step. Called AFTER the op was applied — `before` is a
    /// clone taken beforehand (Arc raws keep both snapshots cheap).
    pub fn record_sheet(&mut self, before: &Sheet, after: &Sheet) {
        self.push_edit(Edit::Sheet {
            before: before.clone(),
            after: after.clone(),
        });
    }

    pub fn undo(&mut self, sheet: &mut Sheet) -> bool {
        let Some(e) = self.undo.pop() else {
            return false;
        };
        Self::undo_edit(&e, sheet);
        self.redo.push(e);
        true
    }

    pub fn redo(&mut self, sheet: &mut Sheet) -> bool {
        let Some(e) = self.redo.pop() else {
            return false;
        };
        Self::redo_edit(&e, sheet);
        self.undo.push(e);
        true
    }

    fn undo_edit(e: &Edit, sheet: &mut Sheet) {
        match e {
            Edit::Cell {
                cell,
                old_raw,
                style,
                ..
            } => {
                sheet.set_raw(cell, old_raw);
                if let Some((old, _)) = style {
                    sheet.set_style(cell, *old);
                }
            }
            Edit::Sheet { before, .. } => *sheet = before.clone(),
            Edit::Batch(edits) => {
                for e in edits.iter().rev() {
                    Self::undo_edit(e, sheet);
                }
            }
        }
    }

    fn redo_edit(e: &Edit, sheet: &mut Sheet) {
        match e {
            Edit::Cell {
                cell,
                new_raw,
                style,
                ..
            } => {
                sheet.set_raw(cell, new_raw);
                if let Some((_, new)) = style {
                    sheet.set_style(cell, *new);
                }
            }
            Edit::Sheet { after, .. } => *sheet = after.clone(),
            Edit::Batch(edits) => {
                for e in edits {
                    Self::redo_edit(e, sheet);
                }
            }
        }
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}
