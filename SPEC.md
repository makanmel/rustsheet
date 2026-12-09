# RustSheet — Specification

A simple desktop spreadsheet. Rust + egui. One sheet. Developed TDD-first:
tests define behavior of a pure model/engine; the UI is a thin shell.

## Grid

- Sparse grid: cells exist only when they have content.
- `CellRef` = column letters + row number, `A1`-style. Columns `A`..`ZZ`, rows `1..`.
- Stored per cell: the raw text the user typed + a cached computed `Value`.

## Cell input

Text typed into a cell (the "raw" string) is interpreted on commit:

| Input | Result |
|---|---|
| `=expr` | formula — parsed, evaluated, recalculated on dependency changes |
| number (`12`, `-3.5`, `1e3`) | `Number` |
| `TRUE` / `FALSE` (case-insensitive) | `Bool` |
| `YYYY-MM-DD` (valid calendar date) | `Date` |
| anything else | `Text` |
| empty | cell removed |

## Value types

- **Number** — f64, displayed trimmed (`12`, `3.5`).
- **Text** — displayed as-is.
- **Bool** — `TRUE`/`FALSE`. In arithmetic and aggregates coerces to `1`/`0`.
- **Date** — stored as days since epoch; displays `YYYY-MM-DD`.
- **Error** — `#ERR!` (bad formula/type), `#REF!` (out-of-range ref), `#DIV/0!`, `#NAME?` (unknown function), `#CYCLE!` (circular reference).

## Formulas

Grammar (case-insensitive keywords, refs):

```
expr     := comparison
compare  := concat ( ('='|'<>'|'<'|'<='|'>'|'>=') concat )?
concat   := additive ( '&' additive )*
additive := multiplicative ( ('+'|'-') multiplicative )*
mult     := unary ( ('*'|'/') unary )*
unary    := '-' unary | primary
primary  := NUMBER | "string" | TRUE | FALSE | DATE-LIT | CELLREF
          | FUNC '(' arg (';' arg)* ')' | '(' expr ')'
arg      := expr | range        (range := CELLREF ':' CELLREF)
```

- Functions: `SUM`, `AVG`, `MIN`, `MAX`. Args: expressions and/or ranges.
- Range aggregates iterate all cells in the rectangle; `Text`/empty ignored, `Bool`→1/0, `Date`→serial number, `Error` propagates.
- Arithmetic: `Number`±`Number`; `Date + Number` → `Date`; `Date - Date` → `Number` (days); `Date - Number` → `Date`; everything else numeric-coercible or `#ERR!`. Division by zero → `#DIV/0!`.
- Concatenation `&` returns Text by joining operand display strings (like `CONCAT`); errors propagate left-to-right. Left-associative, looser than arithmetic and tighter than comparison.
- Comparisons yield `Bool`. `=`/`<>`, `<`,`<=`,`>`,`>=` on Number, Date, Bool, Text (lexicographic).
- Unary minus on Number/Bool only.

## Recalculation & cycles

- On every edit the engine re-evaluates all formula cells in dependency order (DFS over referenced cells).
- A cell whose evaluation reaches itself → `#CYCLE!`, and so do cells depending on it.
- `#REF!` when a reference points outside supported bounds (e.g. row 0 via parse error) — normally refs just evaluate empty cells as 0/ignored.

## CSV persistence

- Separator `;`, fields containing `;`, `"` or newline are wrapped in `"..."`, inner `"` doubled.
- **Save**: writes each cell's *raw* text (formulas preserved). Bounding box only (empty trailing cells as empty fields).
- **Load**: replaces sheet, same interpretation rules as typing. Clears undo history.
- **Export computed**: same layout, but writes displayed *values* (formulas flattened).

## Undo/redo

- Command stack of cell edits `(ref, old_raw, new_raw)`. `Ctrl+Z` undo, `Ctrl+Shift+Z` / `Ctrl+Y` redo.
- A committed cell edit = one undo step (typing bursts coalesce).
- Load clears both stacks.

## UI (egui)

- Virtualized grid: only visible cells drawn; header row/column; scrollbars.
- Click selects; typing overwrites; F2/double-click edits in place;
  `Enter` commits & moves down; `Tab` commits & moves right; `Esc` cancels.
- Formula bar above grid shows/edits the raw text of the selected cell.
- Menu: Open (CSV), Save, Export computed CSV.
- Status bar: selected ref + computed value.

## Modules

- `model` — `CellRef`, `Value`, display formatting.
- `formula` — lexer/parser to AST (`Expr`, `Range`), parse errors.
- `engine` — `Sheet`: sparse cells, `set_raw`, recalc, cycle detection.
- `csv_io` — `save`/`load`/`export_computed`.
- `undo` — `UndoStack`.
- `app` — egui shell (untested glue).

No external deps beyond `eframe`/`egui`.
