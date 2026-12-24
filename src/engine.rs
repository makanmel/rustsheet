use crate::formula::{CmpOp, Expr, GridOp, adjust_ref, parse_formula};
use crate::model::{
    CellRef, MAX_MERGE_CELLS, MAX_ROW_H_PX, ROW_H_PX, Style, Value, civil_from_days,
    days_from_civil, days_in_month,
};
use crate::xlsx_io::parse_fmt_code;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Cell {
    /// What the user typed. Arc so cloning a Sheet bumps refcounts
    /// instead of duplicating every string (keeps job snapshots cheap).
    pub raw: Arc<str>,
    /// Cached evaluated value.
    /// Note: the parsed AST is deliberately NOT stored — 1M tiny AST
    /// allocations dominated the sheet's memory. Raw text is re-parsed
    /// during evaluation instead (each cell parses once per recalc).
    pub value: Value,
    /// Visual style — allocated only when the cell is actually styled.
    pub style: Option<Box<Style>>,
}

/// A merged range — the anchor (map key) owns the rendered content.
/// `saved` stashes covered cells' raws at merge time and `unmerge`
/// writes them back: Excel drops covered content permanently, but
/// keeping it makes unmerge lossless and undo trivially correct.
#[derive(Debug, Clone)]
struct Merged {
    /// span in columns / rows, both >= 1, never 1x1
    w: u32,
    h: u32,
    /// covered-cell raws hidden by the merge (empty raws aren't kept)
    saved: FxHashMap<CellRef, Arc<str>>,
}

/// Excel-style status-bar stats over a selection: `count` is every
/// non-empty cell (Excel's Count — numbers, text, booleans, errors),
/// while `sum`/`nums` only see Number and Date cells, like range SUM
/// which ignores text and booleans.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct SelStats {
    /// non-empty cells in the selection
    pub count: u64,
    /// cells feeding Sum/Avg — the app hides those labels when zero
    pub nums: u64,
    pub sum: f64,
}

impl SelStats {
    /// Mean of the numeric members — only call when `nums > 0`.
    pub fn avg(&self) -> f64 {
        self.sum / self.nums as f64
    }
}

#[derive(Default, Clone)]
pub struct Sheet {
    cells: FxHashMap<CellRef, Cell>,
    row_heights: FxHashMap<u32, f32>,
    /// row-level default styles — a whole-row format op writes ONE
    /// record here instead of materializing ~16k cell styles; cells
    /// typed later inherit it through `style()`'s resolution chain
    row_styles: FxHashMap<u32, Style>,
    /// column-level default styles — same idea for whole-column ops
    /// (Excel's `<col style=...>`); a full-sheet restyle costs 702
    /// records, not 702M cell entries
    col_styles: FxHashMap<u32, Style>,
    /// merge anchor -> record
    merges: FxHashMap<CellRef, Merged>,
    /// covered non-anchor cell -> anchor, for O(1) hit testing
    covered: FxHashMap<CellRef, CellRef>,
    /// bounding box for CSV/navigation
    max_col: u32,
    max_row: u32,
    /// value snapshots of other sheets for `Sheet2!A1` refs, keyed by
    /// UPPERCASE sheet name. Refreshed by the app on every tab switch;
    /// a stale map just means stale cross-sheet reads until the next
    /// refresh (cross-sheet cycles are not detected — see set_extern).
    extern_sheets: FxHashMap<String, FxHashMap<CellRef, Value>>,
}

impl Sheet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn row_height(&self, row: u32) -> f32 {
        self.row_heights.get(&row).copied().unwrap_or(ROW_H_PX)
    }

    pub fn row_heights(&self) -> &FxHashMap<u32, f32> {
        &self.row_heights
    }

    pub fn set_row_height(&mut self, row: u32, height: f32) -> bool {
        if row >= 1_048_576 || !height.is_finite() || height <= 0.0 {
            return false;
        }
        let height = height.clamp(1.0, MAX_ROW_H_PX);
        if self.row_height(row) == height {
            return false;
        }
        if height == ROW_H_PX {
            self.row_heights.remove(&row);
        } else {
            self.row_heights.insert(row, height);
        }
        true
    }

    /// Merge the (c0..=c1, r0..=r1) rect under its top-left anchor.
    /// Covered cells keep their cells-map entries (styles survive) but
    /// their raws move into the record's `saved` stash so the value
    /// engine only sees the anchor — unmerge/undo writes them back.
    /// Rejects 1x1, out-of-xlsx-bounds, overlapping and huge merges;
    /// the "how much content gets hidden" count is the caller's job
    /// (it shows the confirmation before calling).
    pub fn merge(&mut self, c0: u32, c1: u32, r0: u32, r1: u32) -> Result<(), String> {
        let (w, h) = (c1 - c0 + 1, r1 - r0 + 1);
        if w == 1 && h == 1 {
            return Err("a single cell can't be merged".into());
        }
        if c1 >= 16384 || r1 >= 1_048_576 {
            return Err("merge extends past the sheet edge".into());
        }
        if w as u64 * h as u64 > MAX_MERGE_CELLS {
            return Err("merge range is too large".into());
        }
        // any cell of the rect already claimed by another merge =
        // overlap — check both indexes
        for row in r0..=r1 {
            for col in c0..=c1 {
                let cr = CellRef { col, row };
                if self.covered.contains_key(&cr) || self.merges.contains_key(&cr) {
                    return Err("range overlaps an existing merge".into());
                }
            }
        }
        let anchor = CellRef { col: c0, row: r0 };
        let mut saved = FxHashMap::default();
        for row in r0..=r1 {
            for col in c0..=c1 {
                let cr = CellRef { col, row };
                if cr == anchor {
                    continue;
                }
                if let Some(c) = self.cells.get_mut(&cr) {
                    if !c.raw.is_empty() {
                        saved.insert(cr, std::mem::replace(&mut c.raw, "".into()));
                    }
                    c.value = Value::Empty;
                }
                self.covered.insert(cr, anchor);
            }
        }
        self.merges.insert(anchor, Merged { w, h, saved });
        // covered raws left the value graph — re-evaluate dependents
        if !self.merges.get(&anchor).unwrap().saved.is_empty() {
            self.recalc();
        }
        Ok(())
    }

    /// Remove the merge anchored at `anchor` and restore the covered
    /// raws it stashed. No-op when the anchor isn't a merge.
    pub fn unmerge(&mut self, anchor: &CellRef) -> bool {
        let Some(m) = self.merges.remove(anchor) else {
            return false;
        };
        for row in anchor.row..anchor.row + m.h {
            for col in anchor.col..anchor.col + m.w {
                self.covered.remove(&CellRef { col, row });
            }
        }
        for (cr, raw) in &m.saved {
            if let Some(c) = self.cells.get_mut(cr) {
                c.raw = raw.clone();
            } else {
                // the cell was deleted while merged — revive it bare
                self.cells.insert(
                    *cr,
                    Cell {
                        raw: raw.clone(),
                        value: Value::Empty,
                        style: None,
                    },
                );
            }
        }
        if !m.saved.is_empty() {
            self.recalc();
        }
        true
    }

    /// The anchor of the merge `cell` belongs to — itself when it isn't
    /// covered or anchored (the identity case simplifies callers).
    pub fn merged_anchor(&self, cell: &CellRef) -> CellRef {
        self.covered.get(cell).copied().unwrap_or(*cell)
    }

    /// True when `cell` is a non-anchor member of a merge — such cells
    /// don't render or take edits.
    pub fn is_covered(&self, cell: &CellRef) -> bool {
        self.covered.contains_key(cell)
    }

    /// Every merge as (anchor, w, h) — file IO and the paint loop.
    pub fn iter_merges(&self) -> impl Iterator<Item = (&CellRef, u32, u32)> {
        self.merges.iter().map(|(a, m)| (a, m.w, m.h))
    }

    /// The (w, h) span when `cell` anchors a merge.
    pub fn merge_span(&self, anchor: &CellRef) -> Option<(u32, u32)> {
        self.merges.get(anchor).map(|m| (m.w, m.h))
    }

    pub fn raw(&self, r: &CellRef) -> &str {
        self.cells.get(r).map(|c| &*c.raw).unwrap_or("")
    }

    pub fn value(&self, r: &CellRef) -> &Value {
        self.cells.get(r).map(|c| &c.value).unwrap_or(&Value::Empty)
    }

    pub fn cell(&self, r: &CellRef) -> Option<&Cell> {
        self.cells.get(r)
    }

    pub fn max_col(&self) -> u32 {
        self.max_col
    }
    pub fn max_row(&self) -> u32 {
        self.max_row
    }

    pub fn iter_cells(&self) -> impl Iterator<Item = (&CellRef, &Cell)> {
        self.cells.iter()
    }

    /// Selection stats over `(c0, c1, r0, r1)` rects — iterates the
    /// sparse cell map once, so a whole-column selection costs
    /// O(#cells), not O(rect area). Several rects act as a union and
    /// each occupied cell is visited once, so overlapping rects can't
    /// double-count. Covered merge members are skipped (the anchor
    /// carries the value). A cell still awaiting recalc (bulk load)
    /// falls back to interpreting its raw text with the typing rules.
    pub fn sel_stats(&self, rects: &[(u32, u32, u32, u32)]) -> SelStats {
        let mut st = SelStats::default();
        if rects.is_empty() {
            return st;
        }
        // single cell: a direct lookup beats scanning every occupied
        // cell — the usual case on huge sheets
        if rects.len() == 1 && rects[0].0 == rects[0].1 && rects[0].2 == rects[0].3 {
            let (c0, _, r0, _) = rects[0];
            let cr = CellRef { col: c0, row: r0 };
            let Some(cell) = self.cells.get(&cr) else {
                return st;
            };
            if self.covered.contains_key(&cr) {
                return st;
            }
            let tmp;
            let v = match &cell.value {
                Value::Empty if !cell.raw.is_empty() => {
                    tmp = literal_value(&cell.raw);
                    &tmp
                }
                v => v,
            };
            if matches!(v, Value::Empty) {
                return st;
            }
            st.count = 1;
            match v {
                Value::Number(n) => {
                    st.nums = 1;
                    st.sum = *n;
                }
                Value::Date(d) => {
                    st.nums = 1;
                    st.sum = *d as f64;
                }
                _ => {}
            }
            return st;
        }
        let inside = |r: &CellRef| {
            rects
                .iter()
                .any(|&(c0, c1, r0, r1)| r.col >= c0 && r.col <= c1 && r.row >= r0 && r.row <= r1)
        };
        for (cr, cell) in &self.cells {
            if !inside(cr) || self.covered.contains_key(cr) {
                continue;
            }
            // value stays Empty mid-bulk-load until finish_bulk recalcs
            let tmp;
            let v = match &cell.value {
                Value::Empty if !cell.raw.is_empty() => {
                    tmp = literal_value(&cell.raw);
                    &tmp
                }
                v => v,
            };
            if matches!(v, Value::Empty) {
                continue;
            }
            st.count += 1;
            match v {
                Value::Number(n) => {
                    st.nums += 1;
                    st.sum += *n;
                }
                Value::Date(d) => {
                    st.nums += 1;
                    st.sum += *d as f64;
                }
                _ => {}
            }
        }
        st
    }

    /// Set raw text (typing semantics), re-evaluate everything.
    /// Clearing a styled cell keeps it as a styled-but-empty cell —
    /// Delete clears contents only, not formats (Excel semantics).
    pub fn set_raw(&mut self, r: &CellRef, raw: &str) {
        let raw = raw.trim();
        if raw.is_empty() {
            match self.cells.get_mut(r) {
                Some(c) if c.style.is_some() => {
                    c.raw = "".into();
                    c.value = Value::Empty;
                }
                _ => {
                    self.cells.remove(r);
                }
            }
        } else {
            let cell = self.cells.entry(*r).or_insert(Cell {
                raw: "".into(),
                value: Value::Empty,
                style: None,
            });
            cell.raw = raw.into();
        }
        self.recalc();
    }

    /// Bulk load without intermediate recalcs.
    pub fn set_raw_bulk(&mut self, r: &CellRef, raw: &str) {
        let raw = raw.trim();
        if raw.is_empty() {
            return;
        }
        self.cells.insert(
            *r,
            Cell {
                raw: raw.into(),
                value: Value::Empty,
                style: None,
            },
        );
    }

    pub fn finish_bulk(&mut self) {
        self.recalc();
    }

    /// Install the cross-sheet value map and re-evaluate. `self_name`
    /// lets a sheet also reference itself by name (`Sheet1!A1` inside
    /// Sheet1), like Excel. `others` are the workbook's parked sheets.
    pub fn set_extern(&mut self, self_name: &str, others: &[(&str, &Sheet)]) {
        let snapshot = |s: &Sheet| {
            s.iter_cells()
                .map(|(r, c)| (*r, c.value.clone()))
                .collect::<FxHashMap<CellRef, Value>>()
        };
        self.extern_sheets.clear();
        self.extern_sheets
            .insert(self_name.to_uppercase(), snapshot(self));
        for (n, s) in others {
            self.extern_sheets.insert(n.to_uppercase(), snapshot(s));
        }
        self.recalc();
    }

    /// Set or clear a cell's visual style. Creates a blank cell when the
    /// target has no content yet (Excel keeps styled-but-empty cells too).
    /// Does NOT recalc — styles don't affect values.
    pub fn set_style(&mut self, r: &CellRef, style: Option<Style>) {
        match self.cells.get_mut(r) {
            Some(c) => {
                c.style = style.map(Box::new);
                // a cell holding neither content nor style is dead weight
                if c.raw.is_empty() && c.style.is_none() {
                    self.cells.remove(r);
                }
            }
            None => {
                if style.is_some() {
                    self.cells.insert(
                        *r,
                        Cell {
                            raw: "".into(),
                            value: Value::Empty,
                            style: style.map(Box::new),
                        },
                    );
                }
            }
        }
    }

    /// The cell's own style record only — no row/column inheritance.
    /// Use this for writers (restyle bases, xlsx per-cell output) so
    /// inherited row/col formatting isn't flattened into cell records.
    pub fn cell_style(&self, r: &CellRef) -> Option<&Style> {
        self.cells.get(r).and_then(|c| c.style.as_deref())
    }

    /// Resolved style for rendering/copying: cell fields win over row,
    /// row over column, column over the workbook default — Excel's
    /// precedence. Merging is per-field (`Style::layered_over`), so a
    /// cell's fill survives a column's font. Costs at most two extra
    /// hashmap lookups on top of the cell lookup. `None` when no layer
    /// carries a style.
    pub fn style(&self, r: &CellRef) -> Option<Style> {
        let (cell, row, col) = (
            self.cell_style(r),
            self.row_styles.get(&r.row),
            self.col_styles.get(&r.col),
        );
        if cell.is_none() && row.is_none() && col.is_none() {
            return None;
        }
        let mut s = col.copied().unwrap_or_default();
        if let Some(row) = row {
            s = row.layered_over(&s);
        }
        if let Some(cell) = cell {
            s = cell.layered_over(&s);
        }
        Some(s)
    }

    /// Raw row-level style record, if the row was ever formatted.
    pub fn row_style(&self, row: u32) -> Option<&Style> {
        self.row_styles.get(&row)
    }

    /// Raw column-level style record.
    pub fn col_style(&self, col: u32) -> Option<&Style> {
        self.col_styles.get(&col)
    }

    /// All row-level style records (file IO).
    pub fn row_styles(&self) -> &FxHashMap<u32, Style> {
        &self.row_styles
    }

    /// All column-level style records (file IO).
    pub fn col_styles(&self) -> &FxHashMap<u32, Style> {
        &self.col_styles
    }

    /// Set or clear a row's default style. Returns false on no-ops
    /// and on rows past the xlsx bound (a record that can't round-trip
    /// or render inside the grid isn't kept).
    pub fn set_row_style(&mut self, row: u32, style: Option<Style>) -> bool {
        if row >= 1_048_576 || self.row_style(row).copied() == style {
            return false;
        }
        match style {
            Some(s) => {
                self.row_styles.insert(row, s);
            }
            None => {
                self.row_styles.remove(&row);
            }
        }
        true
    }

    /// Set or clear a column's default style — same contract as
    /// `set_row_style`, bounded at xlsx's 16384 columns.
    pub fn set_col_style(&mut self, col: u32, style: Option<Style>) -> bool {
        if col >= 16384 || self.col_style(col).copied() == style {
            return false;
        }
        match style {
            Some(s) => {
                self.col_styles.insert(col, s);
            }
            None => {
                self.col_styles.remove(&col);
            }
        }
        true
    }

    /// Insert a row at index `i`; cells at/below move down, formulas
    /// pointing past it re-target, refs into it stay (the row is new).
    pub fn insert_row(&mut self, i: u32) {
        self.shift_grid(GridOp::InsertRow(i));
    }

    /// Delete row `i`: its cells drop, refs to them become `#REF!`.
    pub fn delete_row(&mut self, i: u32) {
        self.shift_grid(GridOp::DeleteRow(i));
    }

    /// Insert a column at index `i`.
    pub fn insert_col(&mut self, i: u32) {
        self.shift_grid(GridOp::InsertCol(i));
    }

    /// Delete column `i`: its cells drop, refs to them become `#REF!`.
    pub fn delete_col(&mut self, i: u32) {
        self.shift_grid(GridOp::DeleteCol(i));
    }

    /// Rebuild the cell map under `op`: positions move, cells on a
    /// deleted line drop, and every formula raw is rewritten through
    /// `Expr::adjusted` (a deleted ref serializes as `#REF!` inline,
    /// same as Excel). One recalc at the end.
    fn shift_grid(&mut self, op: GridOp) {
        // merges move with the grid: an insert inside a span grows it
        // (insert at the edge only shifts it, like Excel), a delete
        // intersecting it shrinks it, a span reduced to one cell or
        // fully eaten drops. Stashed raws remap like cell positions.
        if !self.merges.is_empty() {
            let col_op = matches!(op, GridOp::InsertCol(_) | GridOp::DeleteCol(_));
            let (axis_i, inserting) = match op {
                GridOp::InsertCol(i) | GridOp::InsertRow(i) => (i, true),
                GridOp::DeleteCol(i) | GridOp::DeleteRow(i) => (i, false),
            };
            // one axis (columns or rows) at a time — the untouched axis
            // maps identically, so it just falls out of the span remap
            let axis = |line: u32| -> Option<u32> {
                adjust_ref(
                    CellRef {
                        col: line,
                        row: line,
                    },
                    op,
                    false,
                )
                .map(|r| if col_op { r.col } else { r.row })
            };
            // survivors of a span carry their new positions; an insert
            // strictly inside adds a member the op didn't map. Only the
            // op's own axis remaps — the other passes through as-is.
            let map_span = |start: u32, len: u32, touched: bool| -> Option<(u32, u32)> {
                if !touched {
                    return Some((start, len));
                }
                let kept: Vec<u32> = (start..start + len).filter_map(axis).collect();
                let first = *kept.first()?;
                let grow = (inserting && axis_i > start && axis_i < start + len) as u32;
                Some((first, kept.len() as u32 + grow))
            };
            let old_merges = std::mem::take(&mut self.merges);
            let mut new_merges = FxHashMap::default();
            for (a, m) in old_merges {
                let Some((r0, h)) = map_span(a.row, m.h, !col_op) else {
                    continue; // all span rows deleted
                };
                let Some((c0, w)) = map_span(a.col, m.w, col_op) else {
                    continue; // all span cols deleted
                };
                if w == 1 && h == 1 {
                    continue; // degenerate merge — Excel drops it too
                }
                let saved: FxHashMap<CellRef, Arc<str>> = m
                    .saved
                    .into_iter()
                    .filter_map(|(cr, raw)| adjust_ref(cr, op, false).map(|p| (p, raw)))
                    .collect();
                new_merges.insert(CellRef { col: c0, row: r0 }, Merged { w, h, saved });
            }
            self.merges = new_merges;
            self.covered.clear();
            for (a, m) in &self.merges {
                for row in a.row..a.row + m.h {
                    for col in a.col..a.col + m.w {
                        if col != a.col || row != a.row {
                            self.covered.insert(CellRef { col, row }, *a);
                        }
                    }
                }
            }
        }
        // row/col metadata maps shift with the grid like cells do —
        // entries on a deleted line drop, inserts re-index the rest
        let col_op = matches!(op, GridOp::InsertCol(_) | GridOp::DeleteCol(_));
        let remap = |m: &FxHashMap<u32, Style>, bound: u32| -> FxHashMap<u32, Style> {
            m.iter()
                .filter_map(|(&line, &st)| {
                    let pos = adjust_ref(
                        CellRef {
                            col: line,
                            row: line,
                        },
                        op,
                        false,
                    )?;
                    let line = if col_op { pos.col } else { pos.row };
                    (line < bound).then_some((line, st))
                })
                .collect()
        };
        if col_op {
            self.col_styles = remap(&self.col_styles, 16384);
        } else {
            self.row_styles = remap(&self.row_styles, 1_048_576);
            self.row_heights = std::mem::take(&mut self.row_heights)
                .into_iter()
                .filter_map(|(row, height)| {
                    let row = adjust_ref(CellRef { col: 0, row }, op, false)?.row;
                    (row < 1_048_576).then_some((row, height))
                })
                .collect();
        }
        let old = std::mem::take(&mut self.cells);
        self.cells = old
            .into_iter()
            .filter_map(|(r, mut c)| {
                let pos = adjust_ref(r, op, false)?;
                if let Some(src) = c.raw.strip_prefix('=').map(str::to_string) {
                    if let Ok(e) = parse_formula(&src) {
                        c.raw = format!("={}", e.adjusted(op).to_source()).into();
                    }
                }
                Some((pos, c))
            })
            .collect();
        self.recalc();
    }

    /// Recompute all cell values in dependency order.
    fn recalc(&mut self) {
        self.max_col = self.cells.keys().map(|r| r.col).max().unwrap_or(0);
        self.max_row = self.cells.keys().map(|r| r.row).max().unwrap_or(0);

        // A dependency chain can run a million cells deep — no thread
        // stack survives that. eval_order walks cell→cell edges with an
        // explicit heap work stack and returns a deps-first order;
        // evaluating in it keeps every Expr::Cell read memo-warm, so
        // eval_cell's recursion only spans the expression tree itself.
        // The big-stack thread stays as a safety net for chains pulled
        // in sideways through range reads (evaluated out of order).
        std::thread::scope(|s| {
            std::thread::Builder::new()
                .stack_size(1 << 30)
                .spawn_scoped(s, || {
                    let keys: Vec<CellRef> = self.cells.keys().copied().collect();
                    let mut memo: FxHashMap<CellRef, Value> = FxHashMap::default();
                    let mut visiting: FxHashSet<CellRef> = FxHashSet::default();
                    for k in self.eval_order(&keys) {
                        let mut stack = Vec::new();
                        let v = self.eval_cell(&k, &mut memo, &mut visiting, &mut stack);
                        if let Some(c) = self.cells.get_mut(&k) {
                            c.value = v;
                        }
                    }
                    // literals, parse errors and cells the dep walk
                    // skipped — each resolves in O(1) off the memo
                    for k in keys {
                        if memo.contains_key(&k) {
                            continue;
                        }
                        let mut stack = Vec::new();
                        let v = self.eval_cell(&k, &mut memo, &mut visiting, &mut stack);
                        if let Some(c) = self.cells.get_mut(&k) {
                            c.value = v;
                        }
                    }
                })
                .expect("spawn recalc thread")
                .join()
                .expect("recalc thread panicked");
        });
    }

    /// Deps-first order over `Expr::Cell` edges via iterative post-order
    /// DFS — the heap `work` stack, not the call stack, absorbs depth.
    /// Literals, missing cells and parse errors are skipped (eval_cell
    /// resolves them in O(1)); back-edges aren't pushed so a cycle
    /// can't loop forever — its members still land in the order and
    /// eval's own `visiting` check emits the #CYCLE!.
    fn eval_order(&self, keys: &[CellRef]) -> Vec<CellRef> {
        let mut order: Vec<CellRef> = Vec::with_capacity(self.cells.len());
        let mut seen: FxHashSet<CellRef> = FxHashSet::default();
        let mut deps: Vec<CellRef> = Vec::new();
        for &k in keys {
            if seen.contains(&k) {
                continue;
            }
            let base = order.len();
            let mut work: Vec<(CellRef, bool)> = vec![(k, false)];
            let mut path: FxHashSet<CellRef> = FxHashSet::default();
            while let Some((r, exit)) = work.pop() {
                if exit {
                    path.remove(&r);
                    order.push(r);
                    continue;
                }
                if seen.contains(&r) || path.contains(&r) {
                    continue;
                }
                let Some(src) = self.cells.get(&r).and_then(|c| c.raw.strip_prefix('=')) else {
                    continue; // literal or missing — not a dep node
                };
                match parse_formula(src) {
                    Err(_) => {
                        seen.insert(r); // eval writes the #ERR!
                    }
                    Ok(expr) => {
                        path.insert(r);
                        work.push((r, true));
                        Self::cell_deps(&expr, &mut deps);
                        for d in deps.drain(..) {
                            if !seen.contains(&d)
                                && !path.contains(&d)
                                && self.cells.get(&d).is_some_and(|c| c.raw.starts_with('='))
                            {
                                work.push((d, false));
                            }
                        }
                    }
                }
            }
            seen.extend(order[base..].iter().copied());
        }
        order
    }

    /// Direct `Expr::Cell` dependencies anywhere in the tree — the only
    /// edges that recurse through eval_cell as a dependency chain
    /// (ranges read cached values, sheet refs read the extern map).
    /// Expression depth is bounded by formula length, so plain
    /// recursion is fine here.
    fn cell_deps(e: &Expr, out: &mut Vec<CellRef>) {
        match e {
            Expr::Cell(r) => out.push(r.cell),
            Expr::Neg(i) => Self::cell_deps(i, out),
            Expr::Concat(a, b)
            | Expr::Add(a, b)
            | Expr::Sub(a, b)
            | Expr::Mul(a, b)
            | Expr::Div(a, b)
            | Expr::Cmp(_, a, b) => {
                Self::cell_deps(a, out);
                Self::cell_deps(b, out);
            }
            Expr::Func(_, args) => {
                for a in args {
                    Self::cell_deps(a, out);
                }
            }
            _ => {}
        }
    }

    /// DFS evaluation with memoization + cycle detection.
    /// `stack` holds the current evaluation path so a back-edge can mark
    /// every member of the cycle (not just the entry point).
    fn eval_cell(
        &self,
        r: &CellRef,
        memo: &mut FxHashMap<CellRef, Value>,
        visiting: &mut FxHashSet<CellRef>,
        stack: &mut Vec<CellRef>,
    ) -> Value {
        if let Some(v) = memo.get(r) {
            return v.clone();
        }
        let Some(cell) = self.cells.get(r) else {
            return Value::Empty;
        };
        // literal (non-formula) cell — literals never recurse, so they
        // don't need a memo slot (saves one map entry per literal cell)
        let Some(src) = cell.raw.strip_prefix('=') else {
            return literal_value(&cell.raw);
        };
        if visiting.contains(r) {
            return Value::Error("#CYCLE!".into());
        }
        match parse_formula(src) {
            Err(_) => {
                // raw starts with '=' but didn't parse
                let v = Value::Error("#ERR!".into());
                memo.insert(*r, v.clone());
                v
            }
            Ok(expr) => {
                visiting.insert(*r);
                stack.push(*r);
                let v = self.eval_expr(&expr, memo, visiting, stack);
                stack.pop();
                visiting.remove(r);
                // If a dependency reported a cycle and this cell is on the
                // cycle path, it stays #CYCLE!. The eval_expr already
                // propagates errors upward, so just store the result.
                memo.insert(*r, v.clone());
                v
            }
        }
    }

    fn eval_expr(
        &self,
        e: &Expr,
        memo: &mut FxHashMap<CellRef, Value>,
        visiting: &mut FxHashSet<CellRef>,
        stack: &mut Vec<CellRef>,
    ) -> Value {
        match e {
            Expr::Num(n) => Value::Number(*n),
            Expr::Str(s) => Value::Text(s.clone()),
            Expr::Bool(b) => Value::Bool(*b),
            Expr::DateLit(d) => Value::Date(*d),
            Expr::Cell(r) => self.eval_cell(&r.cell, memo, visiting, stack),
            // a sheet ref reads the named sheet's cached value — the map
            // was snapshotted by set_extern, so it does not recurse here
            Expr::SheetCell(name, r) => self
                .extern_sheets
                .get(&name.to_uppercase())
                .and_then(|m| m.get(&r.cell))
                .cloned()
                .unwrap_or(Value::Empty),
            Expr::Range(..) | Expr::SheetRange(..) | Expr::ColumnRange(..) => {
                Value::Error("#ERR!".into()) // range outside func
            }
            Expr::ErrRef => Value::Error("#REF!".into()),
            Expr::Empty => Value::Empty,
            Expr::Neg(inner) => {
                let v = self.eval_expr(inner, memo, visiting, stack);
                match v.as_num() {
                    Some(n) => Value::Number(-n),
                    None => v.propagate_or("#ERR!"),
                }
            }
            Expr::Concat(a, b) => {
                let left = self.eval_expr(a, memo, visiting, stack);
                if matches!(left, Value::Error(_)) {
                    return left;
                }
                let right = self.eval_expr(b, memo, visiting, stack);
                if matches!(right, Value::Error(_)) {
                    return right;
                }
                Value::Text(left.display() + &right.display())
            }
            Expr::Add(a, b) => self.arith(a, b, Arith::Add, memo, visiting, stack),
            Expr::Sub(a, b) => self.arith(a, b, Arith::Sub, memo, visiting, stack),
            Expr::Mul(a, b) => self.arith(a, b, Arith::Mul, memo, visiting, stack),
            Expr::Div(a, b) => self.arith(a, b, Arith::Div, memo, visiting, stack),
            Expr::Cmp(op, a, b) => {
                let va = self.eval_expr(a, memo, visiting, stack);
                if let Value::Error(_) = va {
                    return va;
                }
                let vb = self.eval_expr(b, memo, visiting, stack);
                if let Value::Error(_) = vb {
                    return vb;
                }
                match compare(*op, &va, &vb) {
                    Some(b) => Value::Bool(b),
                    None => Value::Error("#ERR!".into()),
                }
            }
            Expr::Func(name, args) => self.eval_func(name, args, memo, visiting, stack),
        }
    }

    fn arith(
        &self,
        a: &Expr,
        b: &Expr,
        op: Arith,
        memo: &mut FxHashMap<CellRef, Value>,
        visiting: &mut FxHashSet<CellRef>,
        stack: &mut Vec<CellRef>,
    ) -> Value {
        let va = self.eval_expr(a, memo, visiting, stack);
        if let Value::Error(_) = va {
            return va;
        }
        let vb = self.eval_expr(b, memo, visiting, stack);
        if let Value::Error(_) = vb {
            return vb;
        }
        // date-aware arithmetic
        match (op, &va, &vb) {
            (Arith::Add, Value::Date(d), Value::Number(n))
            | (Arith::Add, Value::Number(n), Value::Date(d)) => {
                return Value::Date(d + n.round() as i64);
            }
            (Arith::Sub, Value::Date(d), Value::Number(n)) => {
                return Value::Date(d - n.round() as i64);
            }
            (Arith::Sub, Value::Date(a), Value::Date(b)) => return Value::Number((a - b) as f64),
            _ => {}
        }
        let (Some(x), Some(y)) = (Self::arith_num(&va), Self::arith_num(&vb)) else {
            return Value::Error("#ERR!".into());
        };
        match op {
            Arith::Add => Value::Number(x + y),
            Arith::Sub => Value::Number(x - y),
            Arith::Mul => Value::Number(x * y),
            Arith::Div => {
                if y == 0.0 {
                    Value::Error("#DIV/0!".into())
                } else {
                    Value::Number(x / y)
                }
            }
        }
    }

    /// Operand coercion for +-*/ — like `Value::as_num`, but text also
    /// gets a try: Excel parses numeric-looking text in arithmetic, and
    /// a blank/whitespace string acts as 0 so `=B1*C1-D1` over a stray
    /// space or empty-string cell doesn't die with #ERR!.
    fn arith_num(v: &Value) -> Option<f64> {
        match v {
            Value::Text(t) => {
                let t = t.trim();
                if t.is_empty() {
                    Some(0.0)
                } else {
                    t.parse::<f64>().ok()
                }
            }
            _ => v.as_num(),
        }
    }

    fn range_box(&self, expr: &Expr) -> Option<(Option<String>, CellRef, CellRef)> {
        match expr {
            Expr::Range(a, b) => Some((None, a.cell, b.cell)),
            Expr::SheetRange(s, a, b) => Some((Some(s.clone()), a.cell, b.cell)),
            Expr::Cell(r) => Some((None, r.cell, r.cell)),
            Expr::SheetCell(s, r) => Some((Some(s.clone()), r.cell, r.cell)),
            Expr::ColumnRange(sheet, a, b) => {
                let last = if let Some(name) = sheet {
                    self.extern_sheets
                        .get(&name.to_uppercase())
                        .and_then(|cells| cells.keys().map(|r| r.row).max())
                        .unwrap_or(0)
                } else {
                    self.max_row
                };
                Some((
                    sheet.clone(),
                    CellRef {
                        col: a.cell.col,
                        row: 0,
                    },
                    CellRef {
                        col: b.cell.col,
                        row: last.saturating_add(1).min(1_048_575),
                    },
                ))
            }
            _ => None,
        }
    }

    fn blank_at(&self, sheet: Option<&str>, cell: &CellRef) -> bool {
        if let Some(name) = sheet {
            self.extern_sheets
                .get(&name.to_uppercase())
                .and_then(|m| m.get(cell))
                .is_none_or(|v| matches!(v, Value::Empty))
        } else {
            self.raw(cell).is_empty()
        }
    }

    fn eval_match(
        &self,
        args: &[Expr],
        memo: &mut FxHashMap<CellRef, Value>,
        visiting: &mut FxHashSet<CellRef>,
        stack: &mut Vec<CellRef>,
    ) -> Value {
        if !(2..=3).contains(&args.len()) {
            return Value::Error("#ERR!".into());
        }
        let lookup = self.eval_expr(&args[0], memo, visiting, stack);
        if matches!(lookup, Value::Error(_)) {
            return lookup;
        }
        let mode = if let Some(arg) = args.get(2) {
            let value = self.eval_expr(arg, memo, visiting, stack);
            match value.as_num() {
                Some(n) if matches!(n, -1.0 | 0.0 | 1.0) => n,
                _ => return value.propagate_or("#ERR!"),
            }
        } else {
            1.0
        };
        let mut source = &args[1];
        while let Expr::Func(name, args) = source {
            if name != "ARRAYFORMULA" {
                break;
            }
            if args.len() != 1 {
                return Value::Error("#ERR!".into());
            }
            source = &args[0];
        }
        let blank = if let Expr::Func(name, args) = source {
            if name == "ISBLANK" {
                if args.len() != 1 {
                    return Value::Error("#ERR!".into());
                }
                source = &args[0];
                true
            } else {
                false
            }
        } else {
            false
        };
        let Some((sheet, a, b)) = self.range_box(source) else {
            return Value::Error("#ERR!".into());
        };
        let (c0, c1, r0, r1) = (
            a.col.min(b.col),
            a.col.max(b.col),
            a.row.min(b.row),
            a.row.max(b.row),
        );
        if c0 != c1 && r0 != r1 {
            return Value::Error("#N/A".into());
        }
        let length = if c0 == c1 { r1 - r0 + 1 } else { c1 - c0 + 1 };
        let mut found = None;
        for offset in 0..length {
            let cell = CellRef {
                col: c0 + if r0 == r1 { offset } else { 0 },
                row: r0 + if c0 == c1 { offset } else { 0 },
            };
            let value = if blank {
                Value::Bool(self.blank_at(sheet.as_deref(), &cell))
            } else if let Some(name) = &sheet {
                self.extern_sheets
                    .get(&name.to_uppercase())
                    .and_then(|m| m.get(&cell))
                    .cloned()
                    .unwrap_or(Value::Empty)
            } else {
                self.eval_cell(&cell, memo, visiting, stack)
            };
            if matches!(value, Value::Error(_)) {
                return value;
            }
            let order = match (&value, &lookup) {
                (Value::Text(a), Value::Text(b)) => Some(a.to_lowercase().cmp(&b.to_lowercase())),
                (Value::Bool(a), Value::Bool(b)) => Some(a.cmp(b)),
                (Value::Number(_) | Value::Date(_), Value::Number(_) | Value::Date(_)) => value
                    .as_num()
                    .unwrap()
                    .partial_cmp(&lookup.as_num().unwrap()),
                (Value::Empty, Value::Empty) => Some(std::cmp::Ordering::Equal),
                _ => None,
            };
            let hit = if mode == 0.0 {
                match (&value, &lookup) {
                    (Value::Text(text), Value::Text(pattern)) => {
                        wild_match(&pattern.to_lowercase(), &text.to_lowercase())
                    }
                    _ => order == Some(std::cmp::Ordering::Equal),
                }
            } else {
                order.is_some_and(|o| if mode == 1.0 { !o.is_gt() } else { !o.is_lt() })
            };
            if hit {
                found = Some(offset + 1);
                if mode == 0.0 {
                    break;
                }
            }
        }
        found
            .map(|n| Value::Number(n as f64))
            .unwrap_or_else(|| Value::Error("#N/A".into()))
    }

    fn eval_func(
        &self,
        name: &str,
        args: &[Expr],
        memo: &mut FxHashMap<CellRef, Value>,
        visiting: &mut FxHashSet<CellRef>,
        stack: &mut Vec<CellRef>,
    ) -> Value {
        // Excel spells it AVERAGE — same function as AVG
        let name = if name == "AVERAGE" { "AVG" } else { name };
        // scalar/logical functions — eager args, no ranges
        match name {
            "MATCH" => return self.eval_match(args, memo, visiting, stack),
            "ARRAYFORMULA" => {
                if args.len() != 1 {
                    return Value::Error("#ERR!".into());
                }
                return self.eval_expr(&args[0], memo, visiting, stack);
            }
            "ISBLANK" => {
                if args.len() != 1 {
                    return Value::Error("#ERR!".into());
                }
                return if let Some((sheet, a, b)) = self.range_box(&args[0]) {
                    if a != b {
                        return Value::Error("#ERR!".into());
                    }
                    Value::Bool(self.blank_at(sheet.as_deref(), &a))
                } else {
                    Value::Bool(matches!(
                        self.eval_expr(&args[0], memo, visiting, stack),
                        Value::Empty
                    ))
                };
            }
            "VLOOKUP" | "HLOOKUP" => {
                if !(3..=4).contains(&args.len()) {
                    return Value::Error("#ERR!".into());
                }
                let Some((sheet, a, b)) = self.range_box(&args[1]) else {
                    return Value::Error("#ERR!".into());
                };
                let val = self.eval_expr(&args[0], memo, visiting, stack);
                if matches!(val, Value::Error(_)) {
                    return val;
                }
                let index = self.eval_expr(&args[2], memo, visiting, stack);
                let Some(n) = index.as_num() else {
                    return index.propagate_or("#ERR!");
                };
                let (col0, col1) = (a.col.min(b.col), a.col.max(b.col));
                let (row0, row1) = (a.row.min(b.row), a.row.max(b.row));
                let vertical = name == "VLOOKUP";
                let size = if vertical {
                    col1 - col0 + 1
                } else {
                    row1 - row0 + 1
                };
                if !n.is_finite() || n.trunc() < 1.0 || n.trunc() > size as f64 {
                    return Value::Error("#ERR!".into());
                }
                let offset = n.trunc() as u32 - 1;
                let approximate = if let Some(arg) = args.get(3) {
                    let v = self.eval_expr(arg, memo, visiting, stack);
                    let Some(b) = v.as_bool() else {
                        return v.propagate_or("#ERR!");
                    };
                    b
                } else {
                    false
                };
                let crit = if approximate {
                    match Criterion::of(&val) {
                        Criterion::Num(_, n) => Criterion::Num(CmpOp::Le, n),
                        Criterion::Txt(_, s) => Criterion::Txt(CmpOp::Le, s),
                    }
                } else {
                    Criterion::of(&val)
                };
                let mut read = |r: CellRef| {
                    if let Some(s) = &sheet {
                        self.extern_sheets
                            .get(&s.to_uppercase())
                            .and_then(|m| m.get(&r))
                            .cloned()
                            .unwrap_or(Value::Empty)
                    } else {
                        self.eval_cell(&r, memo, visiting, stack)
                    }
                };
                let mut found = None;
                let (first, last) = if vertical { (row0, row1) } else { (col0, col1) };
                for pos in first..=last {
                    let key = if vertical {
                        CellRef {
                            col: col0,
                            row: pos,
                        }
                    } else {
                        CellRef {
                            col: pos,
                            row: row0,
                        }
                    };
                    let v = read(key);
                    if matches!(v, Value::Error(_)) {
                        return v;
                    }
                    if crit.matches(&v) {
                        found = Some(if vertical {
                            CellRef {
                                col: col0 + offset,
                                row: pos,
                            }
                        } else {
                            CellRef {
                                col: pos,
                                row: row0 + offset,
                            }
                        });
                        if !approximate {
                            break;
                        }
                    }
                }
                return found
                    .map(&mut read)
                    .unwrap_or_else(|| Value::Error("#N/A".into()));
            }
            "TEXT" | "LEFT" | "RIGHT" | "MID" | "CONCAT" => {
                let valid = match name {
                    "MID" => args.len() == 3,
                    "CONCAT" => !args.is_empty(),
                    _ => args.len() == 2,
                };
                if !valid {
                    return Value::Error("#ERR!".into());
                }
                let vals: Vec<Value> = args
                    .iter()
                    .map(|a| self.eval_expr(a, memo, visiting, stack))
                    .collect();
                if let Some(e) = vals.iter().find(|v| matches!(v, Value::Error(_))) {
                    return e.clone();
                }
                if name == "CONCAT" {
                    return Value::Text(vals.iter().map(Value::display).collect());
                }
                if name == "TEXT" {
                    let Value::Text(code) = &vals[1] else {
                        return Value::Error("#ERR!".into());
                    };
                    if let Some(serial) = vals[0].as_num() {
                        if let Some(text) = text_date_format(serial, code) {
                            return Value::Text(text);
                        }
                    }
                    let style = Style {
                        num_fmt: parse_fmt_code(code),
                        ..Style::default()
                    };
                    return Value::Text(vals[0].display_fmt(Some(&style)));
                }
                let text = vals[0].display();
                let Some(n) = vals[if name == "MID" { 2 } else { 1 }].as_num() else {
                    return Value::Error("#ERR!".into());
                };
                if !n.is_finite() || n < 0.0 {
                    return Value::Error("#ERR!".into());
                }
                let count = n.trunc() as usize;
                let start = match name {
                    "MID" => {
                        let Some(start) = vals[1].as_num() else {
                            return Value::Error("#ERR!".into());
                        };
                        if !start.is_finite() || start.trunc() < 1.0 {
                            return Value::Error("#ERR!".into());
                        }
                        (start.trunc() as usize).saturating_sub(1)
                    }
                    "RIGHT" => text.chars().count().saturating_sub(count),
                    _ => 0,
                };
                return Value::Text(text.chars().skip(start).take(count).collect());
            }
            "NOW" => {
                if !args.is_empty() {
                    return Value::Error("#ERR!".into());
                }
                return Value::Number(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs_f64() / 86400.0)
                        .unwrap_or(0.0),
                );
            }
            "IFERROR" => {
                if args.len() != 2 {
                    return Value::Error("#ERR!".into());
                }
                let value = self.eval_expr(&args[0], memo, visiting, stack);
                return if matches!(value, Value::Error(_)) {
                    self.eval_expr(&args[1], memo, visiting, stack)
                } else {
                    value
                };
            }
            "ISERROR" => {
                if args.len() != 1 {
                    return Value::Error("#ERR!".into());
                }
                return Value::Bool(matches!(
                    self.eval_expr(&args[0], memo, visiting, stack),
                    Value::Error(_)
                ));
            }
            "IF" => {
                if args.len() < 2 || args.len() > 3 {
                    return Value::Error("#ERR!".into());
                }
                let c = self.eval_expr(&args[0], memo, visiting, stack);
                if let Value::Error(_) = c {
                    return c;
                }
                let Some(b) = c.as_bool() else {
                    return Value::Error("#ERR!".into());
                };
                // lazy like Excel: only the taken branch is evaluated
                return if b {
                    self.eval_expr(&args[1], memo, visiting, stack)
                } else if args.len() == 3 {
                    self.eval_expr(&args[2], memo, visiting, stack)
                } else {
                    Value::Bool(false)
                };
            }
            "AND" | "OR" => {
                let mut acc = name == "AND";
                for arg in args {
                    let v = self.eval_expr(arg, memo, visiting, stack);
                    if let Value::Error(_) = v {
                        return v;
                    }
                    if let Some(b) = v.as_bool() {
                        match name {
                            "AND" => acc &= b,
                            _ => acc |= b,
                        }
                    }
                }
                return Value::Bool(acc);
            }
            "NOT" => {
                if args.len() != 1 {
                    return Value::Error("#ERR!".into());
                }
                let v = self.eval_expr(&args[0], memo, visiting, stack);
                if let Value::Error(_) = v {
                    return v;
                }
                return match v.as_bool() {
                    Some(b) => Value::Bool(!b),
                    None => Value::Error("#ERR!".into()),
                };
            }
            "ABS" => {
                if args.len() != 1 {
                    return Value::Error("#ERR!".into());
                }
                let v = self.eval_expr(&args[0], memo, visiting, stack);
                return match v.as_num() {
                    Some(n) => Value::Number(n.abs()),
                    None => v.propagate_or("#ERR!"),
                };
            }
            "INT" => {
                if args.len() != 1 {
                    return Value::Error("#ERR!".into());
                }
                let value = self.eval_expr(&args[0], memo, visiting, stack);
                return match value.as_num() {
                    Some(n) => Value::Number(n.floor()),
                    None => value.propagate_or("#ERR!"),
                };
            }
            "CEILING" | "FLOOR" => {
                if args.len() != 2 {
                    return Value::Error("#ERR!".into());
                }
                let value = self.eval_expr(&args[0], memo, visiting, stack);
                let Some(n) = value.as_num() else {
                    return value.propagate_or("#ERR!");
                };
                let value = self.eval_expr(&args[1], memo, visiting, stack);
                let Some(sig) = value.as_num() else {
                    return value.propagate_or("#ERR!");
                };
                if sig == 0.0 || !sig.is_finite() || !n.is_finite() {
                    return Value::Error("#ERR!".into());
                }
                let step = sig.abs();
                let scaled = n.abs() / step;
                if !scaled.is_finite() {
                    return Value::Number(n);
                }
                let multiple = if name == "CEILING" {
                    if n == 0.0 {
                        0.0
                    } else {
                        scaled.ceil().max(1.0)
                    }
                } else {
                    scaled.floor()
                };
                let magnitude = multiple * step;
                return if magnitude.is_finite() {
                    Value::Number(magnitude.copysign(n))
                } else {
                    Value::Error("#ERR!".into())
                };
            }
            "ROUNDUP" | "ROUNDDOWN" => {
                if !(1..=2).contains(&args.len()) {
                    return Value::Error("#ERR!".into());
                }
                let value = self.eval_expr(&args[0], memo, visiting, stack);
                let Some(n) = value.as_num() else {
                    return value.propagate_or("#ERR!");
                };
                let digits = if let Some(arg) = args.get(1) {
                    let value = self.eval_expr(arg, memo, visiting, stack);
                    let Some(digits) = value.as_num() else {
                        return value.propagate_or("#ERR!");
                    };
                    digits.trunc()
                } else {
                    0.0
                };
                if !n.is_finite() || !digits.is_finite() {
                    return Value::Error("#ERR!".into());
                }
                if n == 0.0 {
                    return Value::Number(n);
                }
                let scale = 10f64.powi(digits as i32);
                let scaled = n.abs() * scale;
                if scale.is_infinite() || scaled >= 4_503_599_627_370_496.0 {
                    return Value::Number(n);
                }
                if scale == 0.0 {
                    return if name == "ROUNDDOWN" {
                        Value::Number(0.0f64.copysign(n))
                    } else {
                        Value::Error("#ERR!".into())
                    };
                }
                let magnitude = if name == "ROUNDUP" {
                    scaled.ceil().max(1.0) / scale
                } else {
                    scaled.trunc() / scale
                };
                return if magnitude.is_finite() {
                    Value::Number(magnitude.copysign(n))
                } else {
                    Value::Error("#ERR!".into())
                };
            }
            "ROUND" => {
                if args.len() != 2 {
                    return Value::Error("#ERR!".into());
                }
                let v = self.eval_expr(&args[0], memo, visiting, stack);
                let Some(n) = v.as_num() else {
                    return v.propagate_or("#ERR!");
                };
                let d = self.eval_expr(&args[1], memo, visiting, stack);
                let Some(digits) = d.as_num() else {
                    return d.propagate_or("#ERR!");
                };
                let m = 10f64.powi(digits as i32);
                return Value::Number((n * m).round() / m);
            }
            // SUMIF(range, criteria[, sum_range]) / COUNTIF(range, criteria).
            // Criteria cells matching `crit` map by offset onto sum_range's
            // top-left — Excel aligns them cell-for-cell, not by intersection.
            "SUMIF" | "COUNTIF" => {
                let arg_box = |e: &Expr| -> Option<(CellRef, CellRef)> {
                    self.range_box(e)
                        .filter(|(sheet, _, _)| sheet.is_none())
                        .map(|(_, a, b)| (a, b))
                };
                let want = if name == "SUMIF" { 2..=3 } else { 2..=2 };
                let Some((ca, cb)) = args.first().and_then(arg_box) else {
                    return Value::Error("#ERR!".into());
                };
                if !want.contains(&args.len()) {
                    return Value::Error("#ERR!".into());
                }
                let sum_box = if name == "SUMIF" && args.len() == 3 {
                    match arg_box(&args[2]) {
                        Some(b) => b,
                        None => return Value::Error("#ERR!".into()),
                    }
                } else {
                    (ca, cb) // no sum_range → sum the tested cells
                };
                let cv = self.eval_expr(&args[1], memo, visiting, stack);
                if let Value::Error(_) = cv {
                    return cv;
                }
                let crit = Criterion::of(&cv);
                let (mut hits, mut total) = (0usize, 0.0);
                let (row0, row1) = (ca.row.min(cb.row), ca.row.max(cb.row));
                let (col0, col1) = (ca.col.min(cb.col), ca.col.max(cb.col));
                let (sa, sb) = sum_box;
                let (srow0, srow1) = (sa.row.min(sb.row), sa.row.max(sb.row));
                let (scol0, scol1) = (sa.col.min(sb.col), sa.col.max(sb.col));
                for row in row0..=row1 {
                    for col in col0..=col1 {
                        let v = self.eval_cell(&CellRef { col, row }, memo, visiting, stack);
                        if let Value::Error(_) = v {
                            return v;
                        }
                        if !crit.matches(&v) {
                            continue;
                        }
                        hits += 1;
                        if name == "SUMIF" {
                            // aligned cell inside the sum range — offsets
                            // outside its box sum nothing
                            let sc = CellRef {
                                col: scol0 + (col - col0),
                                row: srow0 + (row - row0),
                            };
                            if sc.col >= scol0
                                && sc.col <= scol1
                                && sc.row >= srow0
                                && sc.row <= srow1
                            {
                                let sv = self.eval_cell(&sc, memo, visiting, stack);
                                if let Value::Error(_) = sv {
                                    return sv;
                                }
                                if let Some(n) = sv.as_num() {
                                    total += n;
                                }
                            }
                        }
                    }
                }
                return Value::Number(if name == "COUNTIF" {
                    hits as f64
                } else {
                    total
                });
            }
            // date & financial scalar functions — eager args
            "DATE" | "YEAR" | "MONTH" | "DAY" | "TODAY" | "EDATE" | "DATEDIF" | "DATEIF"
            | "PMT" => {
                return self.eval_date_fin(name, args, memo, visiting, stack);
            }
            _ => {}
        }

        if !matches!(
            name,
            "SUM" | "AVG" | "MIN" | "MAX" | "COUNT" | "COUNTA" | "MEDIAN"
        ) {
            return Value::Error("#NAME?".into());
        }
        if name == "MEDIAN" && args.is_empty() {
            return Value::Error("#ERR!".into());
        }
        let mut vals: Vec<f64> = Vec::new();
        let mut nonempty: usize = 0;
        for arg in args {
            // a range can live on another sheet — read its cached values
            let ext = |name: &str, r: &CellRef| {
                self.extern_sheets
                    .get(&name.to_uppercase())
                    .and_then(|m| m.get(r))
                    .cloned()
                    .unwrap_or(Value::Empty)
            };
            let mut push = |v: Value| -> Result<(), Value> {
                match v {
                    Value::Error(_) => Err(v),
                    _ if v.is_aggregate_member() => {
                        vals.push(v.as_num().unwrap());
                        nonempty += 1;
                        Ok(())
                    }
                    Value::Empty => Ok(()),
                    _ => {
                        nonempty += 1; // text counts for COUNTA only
                        Ok(())
                    }
                }
            };
            match arg {
                Expr::Range(a, b) => {
                    for row in a.cell.row.min(b.cell.row)..=a.cell.row.max(b.cell.row) {
                        for col in a.cell.col.min(b.cell.col)..=a.cell.col.max(b.cell.col) {
                            let v = self.eval_cell(&CellRef { col, row }, memo, visiting, stack);
                            if let Err(e) = push(v) {
                                return e;
                            }
                        }
                    }
                }
                Expr::ColumnRange(..) => {
                    let (sheet, a, b) = self.range_box(arg).unwrap();
                    for row in a.row..=b.row {
                        for col in a.col.min(b.col)..=a.col.max(b.col) {
                            let cell = CellRef { col, row };
                            let value = if let Some(name) = &sheet {
                                ext(name, &cell)
                            } else {
                                self.eval_cell(&cell, memo, visiting, stack)
                            };
                            if let Err(e) = push(value) {
                                return e;
                            }
                        }
                    }
                }
                Expr::SheetRange(name, a, b) => {
                    for row in a.cell.row.min(b.cell.row)..=a.cell.row.max(b.cell.row) {
                        for col in a.cell.col.min(b.cell.col)..=a.cell.col.max(b.cell.col) {
                            let v = ext(name, &CellRef { col, row });
                            if let Err(e) = push(v) {
                                return e;
                            }
                        }
                    }
                }
                _ => {
                    let v = self.eval_expr(arg, memo, visiting, stack);
                    match v {
                        Value::Error(_) => return v,
                        Value::Text(_) if name == "COUNTA" => nonempty += 1,
                        Value::Text(_) => return Value::Error("#ERR!".into()),
                        _ => {
                            if let Err(e) = push(v) {
                                return e;
                            }
                        }
                    }
                }
            }
        }
        match name {
            "COUNT" => return Value::Number(vals.len() as f64),
            "COUNTA" => return Value::Number(nonempty as f64),
            _ => {}
        }
        if vals.is_empty() {
            return match name {
                "SUM" => Value::Number(0.0),
                _ => Value::Error("#DIV/0!".into()),
            };
        }
        match name {
            "MEDIAN" => {
                vals.sort_by(f64::total_cmp);
                let mid = vals.len() / 2;
                Value::Number(if vals.len() % 2 == 0 {
                    vals[mid - 1] / 2.0 + vals[mid] / 2.0
                } else {
                    vals[mid]
                })
            }
            "SUM" => Value::Number(vals.iter().sum()),
            "AVG" => Value::Number(vals.iter().sum::<f64>() / vals.len() as f64),
            "MIN" => Value::Number(vals.iter().copied().fold(f64::INFINITY, f64::min)),
            "MAX" => Value::Number(vals.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
            _ => unreachable!(),
        }
    }

    /// DATE / YEAR / MONTH / DAY / TODAY / EDATE / DATEDIF (DATEIF) / PMT.
    /// All args are eager; every numeric slot coerces through as_num so
    /// an `Expr::Empty` slot acts as 0 (Excel semantics).
    fn eval_date_fin(
        &self,
        name: &str,
        args: &[Expr],
        memo: &mut FxHashMap<CellRef, Value>,
        visiting: &mut FxHashSet<CellRef>,
        stack: &mut Vec<CellRef>,
    ) -> Value {
        let vals: Vec<Value> = args
            .iter()
            .map(|a| self.eval_expr(a, memo, visiting, stack))
            .collect();
        if let Some(e) = vals.iter().find(|v| matches!(v, Value::Error(_))) {
            return e.clone();
        }
        let num = |i: usize| vals.get(i).and_then(|v| v.as_num());
        // Date keeps the serial; everything else truncates like Excel
        let serial = |v: &Value| -> Option<i64> {
            match v {
                Value::Date(d) => Some(*d),
                _ => v.as_num().map(|n| n.trunc() as i64),
            }
        };
        match name {
            "TODAY" => {
                if !args.is_empty() {
                    return Value::Error("#ERR!".into());
                }
                Value::Date(today_days())
            }
            "DATE" => {
                if args.len() != 3 {
                    return Value::Error("#ERR!".into());
                }
                let (Some(y), Some(m), Some(d)) = (num(0), num(1), num(2)) else {
                    return Value::Error("#ERR!".into());
                };
                // Excel normalizes overflow: month 13 → next January,
                // day 32 → next month
                let m0 = (m as i64) - 1;
                let y = (y as i64) + m0.div_euclid(12);
                let m = m0.rem_euclid(12) + 1;
                Value::Date(days_from_civil(y, m, 1) + (d as i64) - 1)
            }
            "YEAR" | "MONTH" | "DAY" => {
                let Some(s) = vals.first().and_then(serial) else {
                    return Value::Error("#ERR!".into());
                };
                if args.len() != 1 {
                    return Value::Error("#ERR!".into());
                }
                let (y, m, d) = civil_from_days(s);
                Value::Number(match name {
                    "YEAR" => y,
                    "MONTH" => m,
                    _ => d,
                } as f64)
            }
            "EDATE" => {
                if args.len() != 2 {
                    return Value::Error("#ERR!".into());
                }
                let (Some(s), Some(mo)) = (vals.first().and_then(serial), num(1)) else {
                    return Value::Error("#ERR!".into());
                };
                let (y, m, d) = civil_from_days(s);
                let m0 = m - 1 + mo as i64;
                let (y, m) = (y + m0.div_euclid(12), m0.rem_euclid(12) + 1);
                // Excel clamps the day to the target month end:
                // EDATE(2024-01-31, 1) → Feb 29, not Mar 2
                let d = d.min(days_in_month(y, m));
                Value::Date(days_from_civil(y, m, d))
            }
            "DATEDIF" | "DATEIF" => {
                if args.len() != 3 {
                    return Value::Error("#ERR!".into());
                }
                let (Some(a), Some(b)) = (serial(&vals[0]), serial(&vals[1])) else {
                    return Value::Error("#ERR!".into());
                };
                match &vals[2] {
                    Value::Text(u) => datedif(a, b, u),
                    _ => Value::Error("#ERR!".into()),
                }
            }
            "PMT" => {
                if !(3..=5).contains(&args.len()) {
                    return Value::Error("#ERR!".into());
                }
                let (Some(rate), Some(nper), Some(pv)) = (num(0), num(1), num(2)) else {
                    return Value::Error("#ERR!".into());
                };
                let fv = num(3).unwrap_or(0.0);
                let when = num(4).unwrap_or(0.0);
                if nper == 0.0 {
                    return Value::Error("#DIV/0!".into());
                }
                if rate == 0.0 {
                    return Value::Number(-(pv + fv) / nper);
                }
                let f = (1.0 + rate).powf(nper);
                Value::Number(-(pv * f + fv) * rate / ((1.0 + rate * when) * (f - 1.0)))
            }
            _ => unreachable!(),
        }
    }
}

fn text_date_format(serial: f64, code: &str) -> Option<String> {
    if !serial.is_finite()
        || serial < (i64::MIN + 1_000_000) as f64
        || serial > (i64::MAX - 1_000_000) as f64
    {
        return None;
    }
    let (year, month, day) = civil_from_days(serial.trunc() as i64);
    let mut chars = code.chars().peekable();
    let mut out = String::new();
    let mut has_date = false;
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                let mut closed = false;
                for literal in chars.by_ref() {
                    if literal == '"' {
                        closed = true;
                        break;
                    }
                    out.push(literal);
                }
                if !closed {
                    return None;
                }
            }
            '\\' => out.push(chars.next()?),
            c if matches!(c.to_ascii_lowercase(), 'y' | 'm' | 'd') => {
                let token = c.to_ascii_lowercase();
                let mut count = 1;
                while chars
                    .peek()
                    .is_some_and(|c| c.to_ascii_lowercase() == token)
                {
                    chars.next();
                    count += 1;
                }
                let part = match (token, count) {
                    ('y', 2) => format!("{:02}", year.rem_euclid(100)),
                    ('y', 4) => format!("{year:04}"),
                    ('m', 1) => month.to_string(),
                    ('m', 2) => format!("{month:02}"),
                    ('d', 1) => day.to_string(),
                    ('d', 2) => format!("{day:02}"),
                    _ => return None,
                };
                has_date = true;
                out.push_str(&part);
            }
            '-' | '/' | '.' | ' ' | ',' => out.push(ch),
            _ => return None,
        }
    }
    has_date.then_some(out)
}

/// Whole days since the epoch for the system clock (no chrono dep).
fn today_days() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| (d.as_secs() / 86400) as i64)
        .unwrap_or(0)
}

/// DATEDIF(start, end, unit) — Excel's undocumented age helper.
/// Units: "D" days, "M" whole months, "Y" whole years, "MD" days
/// ignoring months/years, "YM" months ignoring years, "YD" days
/// ignoring years. Dates are serial days; end must be ≥ start.
fn datedif(a: i64, b: i64, unit: &str) -> Value {
    if b < a {
        return Value::Error("#NUM!".into());
    }
    let (ay, am, ad) = civil_from_days(a);
    let (by, bm, bd) = civil_from_days(b);
    let months = (by - ay) * 12 + (bm - am) - i64::from(bd < ad);
    match unit.to_uppercase().as_str() {
        "D" => Value::Number((b - a) as f64),
        "M" => Value::Number(months as f64),
        "Y" => Value::Number((months.div_euclid(12)) as f64),
        "YM" => Value::Number(months.rem_euclid(12) as f64),
        "MD" => {
            let n = if bd >= ad {
                bd - ad
            } else {
                // wrap: a's month length minus a's day, plus b's day —
                // borrowing from the month that ended before `b`
                let (py, pm) = if bm == 1 { (by - 1, 12) } else { (by, bm - 1) };
                days_in_month(py, pm) - ad + bd
            };
            Value::Number(n as f64)
        }
        "YD" => {
            // a's last anniversary at or before b — b may be in the same
            // month as a, so the base can be by or by-1
            let base = {
                let clamp = |y: i64| days_from_civil(y, am, ad.min(days_in_month(y, am)));
                if clamp(by) <= b {
                    clamp(by)
                } else {
                    clamp(by - 1)
                }
            };
            Value::Number((b - base) as f64)
        }
        _ => Value::Error("#ERR!".into()),
    }
}

#[derive(Clone, Copy)]
enum Arith {
    Add,
    Sub,
    Mul,
    Div,
}

/// A SUMIF/COUNTIF criterion parsed from a cell value or literal:
/// numbers compare numerically, text compares case-insensitively with
/// `*`/`?` wildcards on `=`/`<>` and lexicographically on orderings.
enum Criterion {
    Num(CmpOp, f64),
    Txt(CmpOp, String),
}

/// Split a criteria string's leading comparison operator.
/// `">=5"` → `(Ge, "5")`, `"<>x"` → `(Ne, "x")`, plain → None.
fn crit_prefix(s: &str) -> Option<(CmpOp, &str)> {
    [
        (CmpOp::Ge, ">="),
        (CmpOp::Le, "<="),
        (CmpOp::Ne, "<>"),
        (CmpOp::Gt, ">"),
        (CmpOp::Lt, "<"),
        (CmpOp::Eq, "="),
    ]
    .into_iter()
    .find_map(|(op, p)| s.strip_prefix(p).map(|rest| (op, rest)))
}

impl Criterion {
    /// `of` never fails — Excel treats any value as a valid criterion
    /// (an unmatched kind just selects nothing).
    fn of(v: &Value) -> Criterion {
        match v {
            Value::Number(n) => Criterion::Num(CmpOp::Eq, *n),
            Value::Date(d) => Criterion::Num(CmpOp::Eq, *d as f64),
            Value::Bool(b) => Criterion::Txt(CmpOp::Eq, if *b { "TRUE" } else { "FALSE" }.into()),
            Value::Text(s) => match crit_prefix(s) {
                Some((op, rest)) => rest
                    .parse::<f64>()
                    .map(|n| Criterion::Num(op, n))
                    .unwrap_or_else(|_| Criterion::Txt(op, rest.into())),
                None => s
                    .parse::<f64>()
                    .map(|n| Criterion::Num(CmpOp::Eq, n))
                    .unwrap_or_else(|_| Criterion::Txt(CmpOp::Eq, s.clone())),
            },
            _ => Criterion::Txt(CmpOp::Ne, "".into()), // Empty/Error → match nothing
        }
    }

    fn matches(&self, v: &Value) -> bool {
        let ord = |op: &CmpOp, c: std::cmp::Ordering| match op {
            CmpOp::Eq => c == std::cmp::Ordering::Equal,
            CmpOp::Ne => c != std::cmp::Ordering::Equal,
            CmpOp::Lt => c == std::cmp::Ordering::Less,
            CmpOp::Le => c != std::cmp::Ordering::Greater,
            CmpOp::Gt => c == std::cmp::Ordering::Greater,
            CmpOp::Ge => c != std::cmp::Ordering::Less,
        };
        match (self, v) {
            (Criterion::Num(op, n), _) => v
                .as_num()
                .is_some_and(|x| ord(op, x.partial_cmp(n).unwrap_or(std::cmp::Ordering::Greater))),
            (Criterion::Txt(op, pat), Value::Text(s)) => match op {
                // wildcard equality on text; ordering ops compare literally
                CmpOp::Eq => wild_match(&pat.to_lowercase(), &s.to_lowercase()),
                CmpOp::Ne => !wild_match(&pat.to_lowercase(), &s.to_lowercase()),
                _ => ord(op, s.to_lowercase().cmp(&pat.to_lowercase())),
            },
            (Criterion::Txt(op, pat), Value::Bool(b)) => {
                let name = if *b { "true" } else { "false" };
                match op {
                    CmpOp::Eq => wild_match(&pat.to_lowercase(), name),
                    CmpOp::Ne => !wild_match(&pat.to_lowercase(), name),
                    _ => false,
                }
            }
            _ => false, // empty, error, wrong kind — Excel skips them
        }
    }
}

/// Excel-style wildcard match: `*` any run, `?` one char (already
/// lowercased by the caller).
fn wild_match(pat: &str, s: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = s.chars().collect();
    let (mut i, mut j, mut star, mut mark) = (0, 0, usize::MAX, 0);
    while j < t.len() {
        if i < p.len() && (p[i] == '?' || p[i] == t[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = i;
            mark = j;
            i += 1;
        } else if star != usize::MAX {
            i = star + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    while i < p.len() && p[i] == '*' {
        i += 1;
    }
    i == p.len()
}

impl Value {
    fn propagate_or(self, code: &str) -> Value {
        match self {
            Value::Error(_) => self,
            _ => Value::Error(code.into()),
        }
    }

    /// Boolean coercion for IF/AND/OR/NOT conditions:
    /// Bool → itself, Number → != 0, Empty → false. Text/Error → None.
    fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            Value::Number(n) => Some(*n != 0.0),
            Value::Date(d) => Some(*d != 0),
            Value::Empty => Some(false),
            _ => None,
        }
    }
}

fn compare(op: CmpOp, a: &Value, b: &Value) -> Option<bool> {
    // Empty coerces to "" against text (Excel: `=A1=""` is true for a
    // blank cell); against numbers/bool/date it coerces via as_num → 0
    match (a, b) {
        (Value::Empty, Value::Text(_)) => {
            return compare(op, &Value::Text(String::new()), b);
        }
        (Value::Text(_), Value::Empty) => {
            return compare(op, a, &Value::Text(String::new()));
        }
        _ => {}
    }
    // numeric-ish compare via as_num
    if let (Some(x), Some(y)) = (a.as_num(), b.as_num()) {
        let ord = x.partial_cmp(&y)?;
        return Some(match op {
            CmpOp::Eq => ord == std::cmp::Ordering::Equal,
            CmpOp::Ne => ord != std::cmp::Ordering::Equal,
            CmpOp::Lt => ord == std::cmp::Ordering::Less,
            CmpOp::Le => ord != std::cmp::Ordering::Greater,
            CmpOp::Gt => ord == std::cmp::Ordering::Greater,
            CmpOp::Ge => ord != std::cmp::Ordering::Less,
        });
    }
    if let (Value::Text(x), Value::Text(y)) = (a, b) {
        return Some(match op {
            CmpOp::Eq => x == y,
            CmpOp::Ne => x != y,
            CmpOp::Lt => x < y,
            CmpOp::Le => x <= y,
            CmpOp::Gt => x > y,
            CmpOp::Ge => x >= y,
        });
    }
    if matches!(op, CmpOp::Eq | CmpOp::Ne)
        && ((a.as_num().is_some() && matches!(b, Value::Text(_)))
            || (b.as_num().is_some() && matches!(a, Value::Text(_))))
    {
        return Some(matches!(op, CmpOp::Ne));
    }
    None
}

/// Interpret a raw literal (non-formula) like the typing rules.
pub fn literal_value(raw: &str) -> Value {
    if let Ok(n) = raw.parse::<f64>() {
        return Value::Number(n);
    }
    let up = raw.to_uppercase();
    if up == "TRUE" {
        return Value::Bool(true);
    }
    if up == "FALSE" {
        return Value::Bool(false);
    }
    if let Some(v) = parse_date_text(raw) {
        return v;
    }
    Value::Text(raw.to_string())
}

fn parse_date_text(s: &str) -> Option<Value> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    if !b
        .iter()
        .enumerate()
        .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    {
        return None;
    }
    let y: i64 = s[0..4].parse().ok()?;
    let m: i64 = s[5..7].parse().ok()?;
    let d: i64 = s[8..10].parse().ok()?;
    Value::date_from_ymd(y, m, d)
}
