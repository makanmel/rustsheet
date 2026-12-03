# RustSheet

A lightweight desktop spreadsheet written in Rust with [egui](https://github.com/emilk/egui).
One sheet, CSV persistence, Excel-style formulas — built TDD-first: the engine/model is
covered by unit tests and the UI is a thin shell on top.

![Rust](https://img.shields.io/badge/rust-%23000000.svg?logo=rust&logoColor=white)

## Features

- **Virtualized grid** — 1M rows × 702 columns (`ZZ`), sticky headers, custom scrollbars,
  Excel-like light theme.
- **Formulas** — `=A1+B2`, ranges, `SUM`/`AVG`/`MIN`/`MAX`, comparisons, `;` argument
  separator. Circular references report `#CYCLE!` and propagate to dependents.
- **Typed values** — numbers, `TRUE`/`FALSE`, dates (`YYYY-MM-DD`), text, plus
  `#ERR!`/`#REF!`/`#DIV/0!`/`#NAME?`/`#CYCLE!` errors. Scientific notation display
  (`6.74E+97`) for extreme magnitudes.
- **CSV** — `;` separator with quoting; Save preserves formulas, Export flattens to
  computed values. Loads 1M-row files in seconds via a streaming byte parser.
- **Undo/redo** — `Ctrl+Z` / `Ctrl+Shift+Z` (`Ctrl+Y`), committed edits coalesce.
- **Background workers** — all mutations (edit, load, undo, auto-fit) run on worker
  threads; the sheet stays visible with a spinner in the status bar. Job panics are
  caught and reported instead of hanging.
- **Column resize & auto-fit** — drag a header boundary, double-click it to auto-fit
  to the widest cell (measured with the real render font).
- **Dirty tracking** — Save/Don't save/Cancel prompt on close or open when the
  document has unsaved changes.

## Keys

| Key | Action |
|---|---|
| `Enter` / `Tab` | commit edit, move down / right |
| `F2` or double-click | edit cell in place |
| `Esc` | cancel edit |
| Arrows / `Home` / `End` / `PgUp` / `PgDn` | navigate (`Ctrl` jumps to edges) |
| `Delete` | clear cell |
| typing | overwrite selected cell |

## Build & run

```bash
cargo run --release
```

Debug builds work but are noticeably slower on large CSVs — use `--release`.

## Tests

```bash
cargo test
```

Covers model parsing/formatting, the formula lexer/parser, engine evaluation and
cycle detection, CSV round-trips, and undo. `stress.csv` (1M rows) is generated
locally and gitignored — the load test skips when absent.

## Layout

- `src/model.rs` — `CellRef`, `Value`, display formatting
- `src/formula.rs` — lexer + recursive-descent parser → `Expr` AST
- `src/engine.rs` — `Sheet`: sparse `FxHashMap` cells, recalc on a big-stack thread,
  re-parses formulas on eval (memory > cache speed)
- `src/csv_io.rs` — streaming CSV load/save/export
- `src/undo.rs` — `UndoStack`
- `src/app.rs` — egui shell: grid painter, scrolling, worker-job pipeline

See [SPEC.md](SPEC.md) for the behavioral spec.
