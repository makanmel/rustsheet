use crate::engine::Sheet;
use crate::model::{CellRef, Style};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone)]
enum Edit {
    Cell {
        cell: CellRef,
        /// Arc like Cell.raw — style edits alias the same allocation
        /// instead of cloning the text twice per cell
        old_raw: Arc<str>,
        new_raw: Arc<str>,
        /// Some((before, after)) for style-only edits
        style: Option<(Option<Style>, Option<Style>)>,
    },
    /// whole-sheet structural change (insert/delete row/col) — the cell
    /// map was rebuilt, so snapshots are the only sane inverse. Column
    /// widths live outside `Sheet` (in the app), so they ride along as
    /// their own snapshots or an undo would desync them.
    Sheet {
        before: Sheet,
        after: Sheet,
        before_w: Vec<f32>,
        after_w: Vec<f32>,
    },
    /// one column-resize drag — recorded once on release so per-frame
    /// pointer deltas don't flood the stack
    Width {
        col: usize,
        old: f32,
        new: f32,
    },
    Height {
        row: u32,
        old: f32,
        new: f32,
    },
    /// one row-level style record — a whole-row format op costs a
    /// single entry instead of one edit per cell on the line
    RowStyle {
        row: u32,
        old: Option<Style>,
        new: Option<Style>,
    },
    /// one column-level style record (Excel's `<col style>`)
    ColStyle {
        col: u32,
        old: Option<Style>,
        new: Option<Style>,
    },
    /// one merge/unmerge at `anchor`. The merge record carries the
    /// covered cells' raws, so undo is just unmerge (restore stash)
    /// and redo of a merge re-drops them — no separate cell edits.
    Merge {
        anchor: CellRef,
        w: u32,
        h: u32,
        /// true = this op merged (undo unmerges), false = unmerged
        added: bool,
    },
    /// several cell edits grouped as one undo step (paste, fill, delete,
    /// range restyle). Undo applies them in reverse order — a cut-paste
    /// can touch a cell twice, so last-write must restore first.
    Batch(Vec<Edit>),
}

impl Edit {
    /// One-line description for the undo/redo tooltip.
    fn describe(&self) -> String {
        match self {
            Edit::Cell { cell, style, .. } => {
                if style.is_some() {
                    format!("formatting of {cell}")
                } else {
                    format!("typing in {cell}")
                }
            }
            Edit::Sheet { .. } => "row/column change".into(),
            Edit::Width { col, .. } => {
                format!("width of column {}", CellRef::col_name(*col as u32))
            }
            Edit::Height { row, .. } => format!("height of row {}", row + 1),
            Edit::RowStyle { row, .. } => format!("formatting of row {}", row + 1),
            Edit::ColStyle { col, .. } => {
                format!("formatting of column {}", CellRef::col_name(*col))
            }
            Edit::Merge { added, .. } => {
                if *added {
                    "merge cells".into()
                } else {
                    "unmerge cells".into()
                }
            }
            Edit::Batch(edits) => match edits.as_slice() {
                [single] => single.describe(),
                _ => format!("edit of {} cells", edits.len()),
            },
        }
    }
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
        let old_raw: Arc<str> = sheet
            .cell(cell)
            .map(|c| c.raw.clone())
            .unwrap_or_else(|| "".into());
        if &*old_raw == new_raw.trim() {
            return false;
        }
        sheet.set_raw(cell, new_raw);
        self.push_edit(Edit::Cell {
            cell: *cell,
            old_raw,
            new_raw: new_raw.trim().into(),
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
        let old_style = sheet.cell_style(cell).copied();
        if old_style == new_style {
            return false;
        }
        sheet.set_style(cell, new_style);
        // style edits can't change the raw — alias the cell's Arc so
        // both fields share one allocation (and a pointer compare
        // later tells undo_edit the raw is untouched)
        let raw: Arc<str> = sheet
            .cell(cell)
            .map(|c| c.raw.clone())
            .unwrap_or_else(|| "".into());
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
    /// `before_w`/`after_w` are the column-width table snapshots.
    pub fn record_sheet(
        &mut self,
        before: &Sheet,
        after: &Sheet,
        before_w: &[f32],
        after_w: &[f32],
    ) {
        self.push_edit(Edit::Sheet {
            before: before.clone(),
            after: after.clone(),
            before_w: before_w.to_vec(),
            after_w: after_w.to_vec(),
        });
    }

    /// Record a finished column resize (`old` = width when the drag
    /// started, `new` = width at release). No-ops return false.
    pub fn record_width(&mut self, col: usize, old: f32, new: f32) -> bool {
        if old == new {
            return false;
        }
        self.push_edit(Edit::Width { col, old, new });
        true
    }

    pub fn record_height(&mut self, sheet: &mut Sheet, row: u32, height: f32) -> bool {
        let old = sheet.row_height(row);
        if !sheet.set_row_height(row, height) {
            return false;
        }
        let new = sheet.row_height(row);
        self.push_edit(Edit::Height { row, old, new });
        true
    }

    /// Apply a row-level style and record the inverse — whole-row
    /// selections write one record per row, never per-cell entries.
    pub fn record_row_style(
        &mut self,
        sheet: &mut Sheet,
        row: u32,
        new_style: Option<Style>,
    ) -> bool {
        let old = sheet.row_style(row).copied();
        if !sheet.set_row_style(row, new_style) {
            return false;
        }
        self.push_edit(Edit::RowStyle {
            row,
            old,
            new: new_style,
        });
        true
    }

    /// Apply a column-level style and record the inverse.
    pub fn record_col_style(
        &mut self,
        sheet: &mut Sheet,
        col: u32,
        new_style: Option<Style>,
    ) -> bool {
        let old = sheet.col_style(col).copied();
        if !sheet.set_col_style(col, new_style) {
            return false;
        }
        self.push_edit(Edit::ColStyle {
            col,
            old,
            new: new_style,
        });
        true
    }

    /// Apply a merge of (anchor, w, h) and record it — the covered
    /// cells' raws are stashed inside the merge, so undo only needs
    /// to unmerge to restore them.
    pub fn record_merge(&mut self, sheet: &mut Sheet, anchor: CellRef, w: u32, h: u32) -> bool {
        if sheet
            .merge(
                anchor.col,
                anchor.col + w - 1,
                anchor.row,
                anchor.row + h - 1,
            )
            .is_err()
        {
            return false;
        }
        self.push_edit(Edit::Merge {
            anchor,
            w,
            h,
            added: true,
        });
        true
    }

    /// Apply an unmerge at `anchor` and record the reverse direction —
    /// redo calls `merge` again, which re-stashes the same raws.
    pub fn record_unmerge(&mut self, sheet: &mut Sheet, anchor: CellRef, w: u32, h: u32) -> bool {
        if !sheet.unmerge(&anchor) {
            return false;
        }
        self.push_edit(Edit::Merge {
            anchor,
            w,
            h,
            added: false,
        });
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// "typing in B3", "formatting of A1"… for the button tooltip.
    pub fn undo_desc(&self) -> Option<String> {
        self.undo.last().map(Edit::describe)
    }

    pub fn redo_desc(&self) -> Option<String> {
        self.redo.last().map(Edit::describe)
    }

    pub fn undo(&mut self, sheet: &mut Sheet, widths: &mut [f32]) -> bool {
        self.undo_cancel(sheet, widths, &AtomicBool::new(false))
    }

    pub fn redo(&mut self, sheet: &mut Sheet, widths: &mut [f32]) -> bool {
        self.redo_cancel(sheet, widths, &AtomicBool::new(false))
    }

    /// Undo with a cancellation flag — worker jobs poll it between
    /// batch entries so a huge restyle can abort. An aborted edit goes
    /// back on the stack and the caller drops the half-applied sheet
    /// clone, so the app keeps its pre-job state.
    pub fn undo_cancel(
        &mut self,
        sheet: &mut Sheet,
        widths: &mut [f32],
        cancel: &AtomicBool,
    ) -> bool {
        let Some(e) = self.undo.pop() else {
            return false;
        };
        if !Self::undo_edit(&e, sheet, widths, cancel) {
            self.undo.push(e);
            return false;
        }
        self.redo.push(e);
        true
    }

    pub fn redo_cancel(
        &mut self,
        sheet: &mut Sheet,
        widths: &mut [f32],
        cancel: &AtomicBool,
    ) -> bool {
        let Some(e) = self.redo.pop() else {
            return false;
        };
        if !Self::redo_edit(&e, sheet, widths, cancel) {
            self.redo.push(e);
            return false;
        }
        self.undo.push(e);
        true
    }

    /// Copy as much of `src` as fits into `dst` — the app's width
    /// table is fixed-length, snapshots may differ after col ops.
    fn restore_widths(dst: &mut [f32], src: &[f32]) {
        let n = dst.len().min(src.len());
        dst[..n].copy_from_slice(&src[..n]);
    }

    /// Returns false when `cancel` aborted a batch part-way through.
    /// Single edits can't be interrupted, so they always return true.
    fn undo_edit(e: &Edit, sheet: &mut Sheet, widths: &mut [f32], cancel: &AtomicBool) -> bool {
        match e {
            Edit::Cell {
                cell,
                old_raw,
                new_raw,
                style,
            } => {
                // style-only edit: the raw never changed — set_raw would
                // force a pointless re-parse + full recalc per cell
                if old_raw != new_raw {
                    sheet.set_raw(cell, old_raw);
                }
                if let Some((old, _)) = style {
                    sheet.set_style(cell, *old);
                }
            }
            Edit::Sheet {
                before, before_w, ..
            } => {
                *sheet = before.clone();
                Self::restore_widths(widths, before_w);
            }
            Edit::Width { col, old, .. } => {
                if let Some(w) = widths.get_mut(*col) {
                    *w = *old;
                }
            }
            Edit::Height { row, old, .. } => {
                sheet.set_row_height(*row, *old);
            }
            Edit::RowStyle { row, old, .. } => {
                sheet.set_row_style(*row, *old);
            }
            Edit::ColStyle { col, old, .. } => {
                sheet.set_col_style(*col, *old);
            }
            Edit::Merge {
                anchor,
                w,
                h,
                added,
            } => {
                if *added {
                    // unmerging writes the stashed raws back by itself
                    sheet.unmerge(anchor);
                } else {
                    let _ = sheet.merge(
                        anchor.col,
                        anchor.col + w - 1,
                        anchor.row,
                        anchor.row + h - 1,
                    );
                }
            }
            Edit::Batch(edits) => {
                for e in edits.iter().rev() {
                    if cancel.load(Ordering::Relaxed) || !Self::undo_edit(e, sheet, widths, cancel)
                    {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn redo_edit(e: &Edit, sheet: &mut Sheet, widths: &mut [f32], cancel: &AtomicBool) -> bool {
        match e {
            Edit::Cell {
                cell,
                old_raw,
                new_raw,
                style,
            } => {
                if old_raw != new_raw {
                    sheet.set_raw(cell, new_raw);
                }
                if let Some((_, new)) = style {
                    sheet.set_style(cell, *new);
                }
            }
            Edit::Sheet { after, after_w, .. } => {
                *sheet = after.clone();
                Self::restore_widths(widths, after_w);
            }
            Edit::Width { col, new, .. } => {
                if let Some(w) = widths.get_mut(*col) {
                    *w = *new;
                }
            }
            Edit::Height { row, new, .. } => {
                sheet.set_row_height(*row, *new);
            }
            Edit::RowStyle { row, new, .. } => {
                sheet.set_row_style(*row, *new);
            }
            Edit::ColStyle { col, new, .. } => {
                sheet.set_col_style(*col, *new);
            }
            Edit::Merge {
                anchor,
                w,
                h,
                added,
            } => {
                if *added {
                    let _ = sheet.merge(
                        anchor.col,
                        anchor.col + w - 1,
                        anchor.row,
                        anchor.row + h - 1,
                    );
                } else {
                    sheet.unmerge(anchor);
                }
            }
            Edit::Batch(edits) => {
                for e in edits {
                    if cancel.load(Ordering::Relaxed) || !Self::redo_edit(e, sheet, widths, cancel)
                    {
                        return false;
                    }
                }
            }
        }
        true
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}
