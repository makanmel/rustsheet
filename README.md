# RustSheet

A lightweight desktop spreadsheet written in Rust with [egui](https://github.com/emilk/egui).
Multi-tab workbooks, CSV & XLSX persistence, Excel-style formulas — built TDD-first: the
engine/model is covered by unit tests and the UI is a thin shell on top.

![Rust](https://img.shields.io/badge/rust-%23000000.svg?logo=rust&logoColor=white)

## Features

- **Virtualized grid** — 1M rows × 702 columns (`ZZ`), sticky headers, custom scrollbars,
  Excel-like light theme.
- **Formulas** — `=A1+B2`, ranges, `SUM`/`AVG`/`MIN`/`MAX`/`MEDIAN`, `IF`,
  `AND`/`OR`/`NOT`, `COUNT`/`COUNTA`/`COUNTIF`, `SUMIF`, `ABS`/`ROUND`,
  `VLOOKUP`/`HLOOKUP`, `TEXT`, `LEFT`/`RIGHT`/`MID`, `CONCAT`, `TODAY`/`NOW`/
  `YEAR`/`MONTH`/`DAY`, comparisons, `;` argument separator, postfix `%`.
  Join display strings with `&` (e.g. `=A1&"*"`); arithmetic binds before
  concatenation, comparisons after it.
  Cross-sheet refs `Sheet2!A1` / `'My Sheet'!A1` / `2022!B367:2022!B372`. Blank and
  numeric-looking text coerce in arithmetic like Excel. Circular references report
  `#CYCLE!` and propagate to dependents.
- **Formula editing** — formula bar + name box, `F4` cycles `$` anchors under the
  caret, referenced cells get Excel-style colored outlines while you type.
- **Find & replace** — `Ctrl+F`, case-insensitive over raw cell text (formula
  source included), next/prev wraps, replace one or all in a single undo step.
- **Typed values** — numbers, `TRUE`/`FALSE`, dates (`YYYY-MM-DD`), text, plus
  `#ERR!`/`#REF!`/`#DIV/0!`/`#NAME?`/`#CYCLE!` errors. Scientific notation display
  (`6.74E+97`) for extreme magnitudes; 15-significant-digit display suppresses f64 noise.
- **Cell styles** — bold/italic, font family (system fonts, scanned in the background),
  text/fill colors, left/center/right alignment, and number formats (`0`, `0.00`,
  `#,##0.00`, `$`/`€`/`£`/`₴` currency, `0%`, `0.0%`, `yyyy-mm-dd`, free-text Excel
  codes) plus `.0+`/`.0-` decimal stepper buttons. Styled-but-empty cells are
  preserved, including through XLSX round-trips.
- **Multi-tab** — `+` adds a sheet, double-click a tab renames it; all sheets
  persist in a single `.xlsx`.
- **Selection** — single cell, drag/Shift+click ranges, whole row/column via header click,
  select-all via the corner or `Ctrl+A`. `Delete` clears contents only (formats survive).
- **Fill handle** — drag the selection's corner square: literals repeat, numbers/dates
  step, formulas shift references.
- **Clipboard** — copy/cut/paste as TSV with formula ref-shifting; cut ranges clear on
  paste.
- **Insert/delete rows & columns** — right-click a header; cells move, formula references
  re-target (`A5` → `A6` below an insert), ranges shrink, deleted references become `#REF!`.
- **XLSX** — load/save `.xlsx` with formulas, shared formulas, cached values, styles and
  number formats round-tripping. Save As keeps the original format.
- **CSV** — `;` separator with quoting; Save preserves formulas, Export flattens to
  computed values. Loads 1M-row files in seconds via a streaming byte parser.
- **Undo/redo** — `Ctrl+Z` / `Ctrl+Shift+Z` (`Ctrl+Y`), committed edits coalesce; grid
  operations undo as a single step.
- **Background workers** — all mutations (edit, load, undo, auto-fit, insert/delete) run on
  worker threads; the sheet stays visible with a spinner in the status bar. Job panics are
  caught and reported instead of hanging.
- **Column resize & auto-fit** — drag a header boundary (edge only), double-click it to
  auto-fit to the widest cell (measured with the real render font).
- **Dirty tracking** — Save/Don't save/Cancel prompt on close or open when the
  document has unsaved changes.
- **About** — `?` button on the toolbar shows version/build and feature highlights.

## Keys

| Key | Action |
|---|---|
| `Enter` / `Tab` | commit edit, move down / right |
| `F2` or double-click | edit cell in place |
| `Esc` | cancel edit |
| Arrows / `Home` / `End` / `PgUp` / `PgDn` | navigate (`Ctrl` jumps to edges) |
| `Ctrl+A` | select all |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | copy / cut / paste |
| `Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y` | undo / redo |
| `F4` (in edit) | cycle `$` anchors on the ref under the caret |
| `Delete` | clear cell contents (keeps formatting) |
| typing | overwrite selected cell |

## Build & run

```bash
cargo run --release
```

Debug builds work but are noticeably slower on large files — use `--release`.

## Tests

```bash
cargo test
```

Covers model parsing/formatting, the formula lexer/parser and ref-shifting, engine
evaluation and cycle detection, insert/delete grid ops, CSV & XLSX round-trips, and undo.
`stress.csv` (1M rows) is generated locally and gitignored — the load test skips when absent.

## Layout

- `src/model.rs` — `CellRef`, `Value`, `Style`, `NumFmt`, display formatting
- `src/formula.rs` — lexer + recursive-descent parser → `Expr` AST, ref shift/adjust
- `src/engine.rs` — `Sheet`: sparse `FxHashMap` cells, recalc on a big-stack thread,
  insert/delete rows & columns, re-parses formulas on eval (memory > cache speed)
- `src/csv_io.rs` — streaming CSV load/save/export
- `src/xlsx_io.rs` — XLSX load (zip + XML) & save (`rust_xlsxwriter`), styles & numFmts
- `src/undo.rs` — `UndoStack` (cell edits, style edits, whole-sheet snapshots)
- `src/app.rs` — egui shell: grid painter, scrolling, selection, worker-job pipeline

See [SPEC.md](SPEC.md) for the behavioral spec.
