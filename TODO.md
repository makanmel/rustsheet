# TODO

Ordered by effort (easiest first). Checked items are done.

## 1. More functions
- ✓ `IF(cond; then; else)` — lazy else-branch or eager-eval with error tolerance
- ✓ `AND(...)`, `OR(...)`, `NOT(...)`
- ✓ `COUNT(range)` — numeric cells only
- ✓ `COUNTA(range)` — non-empty cells
- ✓ `ABS`, `ROUND(n; digits)` — cheap numeric builtins
- ✓ tests in `tests/engine.rs` / `tests/engine.rs`

## 2. Copy/paste
- ✓ `Ctrl+C` / `Ctrl+X` / `Ctrl+V` — copies cell raw text; paste expands
      TSV blocks at row+dr/col+dc with typing semantics; cut clears source
- ✓ Multi-cell selection (click-drag, Shift+click/arrows); range
     copy/cut/paste + Delete; name box shows `A1:C5`
- ✓ TSV via egui `Event::Paste`/`copy_text` (no arboard needed)
- ✓ formulas paste with shifted refs — internal copies detected via the
     stored TSV, refs shifted by block offset (`shift_raw`)

## 3. Autofill (fill handle)
- ✓ Small square at selection bottom-right; drag extends a virtual range
- ✓ Fill on release: literals repeat, numbers/dates increment by delta,
      formulas shift refs by offset
- ✓ AST ref-shift helper (also used by copy/paste)
- ✓ runs through `run_job` with spinner

## 4. Cell formatting
- ✓ `Style { bold, italic, text_color, fill, align, num_fmt }` on `Cell`
- ✓ Format toolbar/ribbon; color pickers
- ✓ Paint styled cells (font family + color + alignment)
- ✓ Number formats: `0`, `0.00`, `0%`, `0.0%`, `yyyy-mm-dd` — `NumFmt`
     on `Style`, `display_fmt` honors it in grid/status/autofit,
     toolbar combobox, XLSX round-trip via numFmt codes

## 4.5. XLSX persistence (styles live here)
- ✓ Save `.xlsx` via `rust_xlsxwriter` — raw formulas, cached values, styles
- ✓ Load `.xlsx` via direct zip+XML parse — formulas (incl. shared, via
      ref-shifting), values, and styles round-trip; test in `tests/xlsx_io.rs`
- ✓ File dialog gains `.xlsx` filter; `.csv` stays for plain dumps

## 5. Insert/delete rows & columns
- ✓ Engine ops: `insert_row`, `delete_row`, `insert_col`, `delete_col`
- ✓ Rebuild cells map with shifted `CellRef`s
- ✓ Formula refs shift: `A5` in a formula above an inserted row → `A6`;
      deleted refs → `#REF!` (`Expr::ErrRef`); ranges shrink via
      endpoint clamping
- ✓ UI: right-click a row/col header → insert/delete; one snapshot
      undo per op; selection remapped through `adjust_ref`
