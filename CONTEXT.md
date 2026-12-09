# CONTEXT — session handoff (keep current; read this first in a new chat)

Single-file bridge for new conversations. Update it at the end of each task
so a fresh chat can resume from zero context. Do not commit this file until
the next milestone commit.

## Project
RustSheet — lightweight desktop spreadsheet, Rust + egui/eframe 0.31.
Windows dev box. One binary `rustsheet.exe`.

## Commands
- `cargo run --release` — run (debug is slow on big files)
- `cargo fmt` after edits — always
- `cargo check` fast verify; `cargo test` 86 tests, all green
- `cargo build --release` FAILS with "Access is denied" while the app is
  running — ask the user to close it first

## Layout
- `src/model.rs` — `CellRef`, `Value`, `Style`, `NumFmt` (incl. grouped
  currency presets), `display_fmt` (15-significant-digit, suppresses f64
  noise), system font registry (`font_list`, `register_font_family`,
  `font_index`) loaded via `ttf-parser`
- `src/formula.rs` — lexer + recursive-descent `Expr` AST: `Ref`, `Range`,
  `SheetCell/SheetRange` (`Sheet2!A1`, `'My Sheet'!A1`, and repeated
  qualifiers `2022!B367:B372`), `ErrRef`, `Empty` (omitted fn args);
  `shift_raw`/`adjust_ref` for copy/paste, fill, insert/delete
- `src/engine.rs` — `Sheet` sparse `FxHashMap` cells, dependency recalc on
  a big-stack thread, `IF/AND/OR/NOT/COUNT/COUNTA/ABS/ROUND`, `Criterion`
  machinery (SUMIF-ready), postfix `%`, blank/numeric-text coercion = 0,
  `insert_row/col`, `delete_row/col`
- `src/find.rs` — Search over raw text, row-major hits, Unicode-safe literal
  replacement, wrapping next_hit, undo-batched replacement through typing
- `src/csv_io.rs` — streaming `;` CSV load/save + computed-values export
- `src/xlsx_io.rs` — zip+XML load (shared formulas, styles, numFmts,
  multi-sheet), `rust_xlsxwriter` save (cached values)
- `src/undo.rs` — `UndoStack`: `can_undo`/`can_redo`, `begin_batch`/
  `record_*`/`end_batch`
- `src/app.rs` — egui shell. Multi-tab (`self.tabs` of `SheetTab`),
  worker `run_job`/`poll_job` for all mutations, grid painter + custom
  scrollbars, formula bar + name box, edit-mode ref outlines, fill handle,
  clipboard TSV with ref-shift, confirm dialogs, About window,
  panic hook -> `%TEMP%/rustsheet-panic.log`
- `tests/` — one file per src module; keep them passing, add regressions

## Conventions / pitfalls learned
- Mutations go through `run_job` (worker thread + spinner); each UI action
  = ONE undo step via `begin_batch`/`end_batch`
- egui `ComboBox` owns its internal `ScrollArea` — you cannot style it
  per-combo; `ctx.style_mut(|s| s.spacing.scroll.floating = false)` in
  `update()` makes all bars classic/persistent
- `ComboBox::height(h)` sets the popup viewport; `set_min_height` inside
  `show_ui` only pads scroll CONTENT. `.width` = closed button only;
  `set_min_width` inside sets popup width
- `egui debug_panic`/nan checks are debug-only — release crashes are real
  unwraps; there is no console on the windows-subsystem binary, use the
  panic log hook
- `ViewportBuilder::with_min_inner_size([320,240])` is required — a
  zero-height window used to panic the glow surface on resize-release
- `clippy::redundant_field_names` on `Expr::Ref { ref_: .. }` — keep the
  struct literal with the field name or silence the lint

## Current state — v0.5.0 (released)
GitHub Release v0.5.0 has `rustsheet.exe` attached (v0.4.0 = functions,
v0.3.0 at 43d0967). Feature set: multi-tab workbooks, cross-sheet refs,
formula ref outlines while editing (F4 $-anchor cycling), num-fmt
dropdown (currencies, free-text codes, `.0+`/`.0-` steppers), coercion
fixes, non-floating scrollbars, gated Ctrl+Z/Y, resize-crash fix, min
window size. v0.4.0 added 9+4 functions (MEDIAN, VLOOKUP/HLOOKUP, TEXT,
LEFT/RIGHT/MID, NOW, CONCAT, SUMIF/COUNTIF, TODAY/YEAR/MONTH/DAY).
v0.5.0 adds Ctrl+F find/replace (src/find.rs) and fixes xlsx load of
GeneralRef entities (Google Sheets <>"" formulas) + TEXT yy/mm/dd codes.
README/TODO/spec/help dialog were updated with the release.

## Recent work — 2026-12-09
- Google Sheets formula backlog item 0 fixed after reproducing with failing
  tests before production edits. Exact app commit retained formula-bar quotes
  but evaluated #ERR!; save/reload lost <> (raw became IF(A2"";...)).
  A desktop/manual GUI run was unavailable; app commit/poll/bar buffer tested.
- Root cause of XML character loss: quick-xml 0.42 emits GeneralRef separately
  from Text; load_sheet_part and parse_shared_strings ignored those events.
  text_of only unescaped Text chunks, so it could not restore dropped events.
  Loader now appends decoded entities/character refs; text trimming is off
  for cell/shared-string content to preserve spaces around entity boundaries.
  our_formula and Expr::to_source were not responsible and remain unchanged.
- Exact formula evaluation also needed numeric/date-vs-text equality handling:
  nonblank dates/numbers differ from empty text rather than yielding #ERR!.
  Bare-reference IF now accepts Date serial 0/nonzero; Number already worked.
  IF false with absent else -> FALSE, omitted slot -> Empty, "" -> Text("")
  were already correct and were retained.
- TEXT yyyy-mm previously mapped to NumFmt::Date and rendered yyyy-mm-dd,
  NOT General/raw serial as suspected. TEXT now handles yy/yyyy, m/mm, d/dd
  combinations directly (including separators, escaped/quoted literals);
  other formats still use the existing numeric formatter. Epoch remains Unix.
- Added app commit/formula-bar regression, engine format/coercion tests,
  real XLSX round-trip and entity-encoded XLSX tests (named/numeric refs,
  quotes, <> and ampersands). cargo fmt/check/test + diff checks pass:
  86 tests; existing duplicate test-attribute warning remains unrelated.

- Added Ctrl+F find/replace toolbar below the formula bar (active sheet only).
  Case-insensitive substring search over RAW text includes formula source.
  Next/Prev and Enter/Shift+Enter wrap row-major; Close/Esc dismiss the bar.
  Count is selected hit index (0 when selection is not a hit) of total cells.
- Hit cache refreshes on query changes, completed jobs (including undo/redo),
  tab switches/new documents/workbook changes through sync_extern.
  find_step uses normal select plus reveal_selection so a single repeated
  hit also scrolls back into view after manual scrolling.
- Replace changes all non-overlapping occurrences in the selected hit then
  advances after worker completion. Replace All snapshots hits and runs in
  one run_job with one undo batch. Replacements are literal, preserve styles,
  re-type values and recalculate via UndoStack::record/Sheet::set_raw.
  Empty query matches nothing. Whole-cell matching was intentionally skipped.
- Search uses per-character Unicode lowercase with original byte-boundary
  mapping; it never slices a UTF-8 character or partially replaces a lowercase
  expansion. No regex syntax or replacement interpolation.
- cargo fmt/check/test and git diff --check passed: 81 tests, including five
  find integration tests and two app worker/cache/scroll-state tests. Existing
  duplicate #[test] warning remains. GUI interactions not manually exercised.

- Added MEDIAN (shared aggregate collection; even counts average the middle
  pair), VLOOKUP/HLOOKUP, TEXT, Unicode LEFT/RIGHT/MID, NOW, scalar CONCAT.
- Lookup misses return `#N/A`. Omitted/FALSE fourth arg = exact first match
  using Criterion (case-insensitive wildcards); TRUE = last key <= lookup
  value in traversal order. Indices are 1-based, truncated, bounds-checked.
  Local/reversed and external ranges work; matched values retain their type.
- TEXT reuses `xlsx_io::parse_fmt_code` + `Value::display_fmt` with a temporary
  Style. There is no NumFmt::from_xlsx in this checkout. Unsupported format
  codes fall back to General, matching existing formatting behavior.
- NOW is a Number of fractional UTC days since 1970-01-01, consistent with
  TODAY's epoch. It recalculates on normal sheet recalc, not on a timer.
- LEFT/RIGHT require two args; MID uses 1-based start. Negative counts or
  start < 1 return #ERR!; slicing uses Unicode scalar values, not bytes.
- CONCAT joins scalar display strings (ranges are not supported); errors
  propagate. New fixed-arity functions reject bad arity with #ERR!.
- cargo fmt/check/test and git diff --check passed (74 tests). Existing
  duplicate #[test] warning in tests/formula.rs remains unrelated.

## Backlog (easiest first, mirrors TODO.md style)
0. Google Sheets IF/TEXT formula FIXED — ignored XML GeneralRef events
   dropped operators/entity-encoded quotes; date-vs-empty-text comparison,
   date truthiness and TEXT year/month token formatting also corrected.
1. More functions — `SUMIF`/`COUNTIF`/`TODAY`/`YEAR`/`MONTH`/`DAY` DONE.
   `MEDIAN`, `VLOOKUP`/`HLOOKUP`, `TEXT`, `LEFT`/`RIGHT`/`MID`,
   `NOW`, scalar `CONCAT` DONE. Optional follow-up: CONCAT range arguments.
2. Find & replace (`Ctrl+F`) DONE — toolbar, raw search, wrapping navigation,
   single/all replacement with undo. Optional follow-up: whole-cell mode.
3. Sort range — engine op + toolbar dialog
4. Row heights — mirror `col_widths` + row-header edge drag
5. Freeze panes — split cell band into quadrants over existing scroll
6. Named ranges — name->range map resolved in parser
7. AutoFilter — header dropdown + hidden-row set
8. Conditional formatting — paint-time style rules
9. Charts — egui_plot widget over a selected range
