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
- `cargo check` fast verify; `cargo test` 161 tests, all green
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
- `src/sort.rs` — stable row sorting within a box, evaluated key snapshot,
  sparse raw/style movement through one UndoStack batch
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

## Current state — v0.10.0 (released)
GitHub Release v0.10.0 has `rustsheet.exe` attached (v0.9.0 =
document tabs + status-bar stats, v0.8.0 = cell borders + Merge &
Center, v0.3.0 at 43d0967). v0.10.0 adds: column/row style defaults
— sparse row_styles/col_styles on Sheet, `style()` resolves per-field
cell > row > column (bool fields OR — no "unset" expressible),
`cell_style()` is the raw layer for writers; `line_sel()` routes
header-selection restyle/borders/clear-fmt/decimals/delete to
per-line workers writing ONE record each — retires 4e's 702M-cell
residual; Edit::RowStyle/ColStyle undo, shift_grid remaps, xlsx
<col style>/<row s customFormat> round-trip; Phosphor icon-font
toolbar — `egui-phosphor` 0.9, `src/ui/icons.rs` ToolbarAction +
icon_button, font registered inside BOTH load_system_fonts and
spawn_font_scan (set_fonts wipes outside registrations), assets/*.png
deleted. About/README/SPEC updated with the release.

## Recent work — 2026-12-24
- Toolbar PNG icons replaced by the Phosphor icon font (`egui-phosphor`
  0.9 = egui 0.31): new `src/ui/icons.rs` (`ToolbarAction` + `icon_button`,
  bin-crate module via `mod ui` in main.rs), glyphs colored via
  `ui.visuals().text_color()` and sized 20pt so theme/HiDPI follow egui.
  Phosphor is registered inside BOTH `load_system_fonts` and
  `spawn_font_scan` — each rebuilds `FontDefinitions` from scratch and
  `set_fonts` wipes anything registered outside them. Undo/redo use
  `add_enabled_ui` so disabled greys automatically. `assets/` deleted.

## Recent work — 2026-02-13
- Backlog 4b DONE: Merge & Center. Sheet keeps `merges` (anchor ->
  Merged{w,h,saved}) plus a `covered` covered->anchor index. Merging
  moves covered cells' raws into the record's `saved` stash and leaves
  the cell-map entries/styles in place — unlike Excel's permanent
  drop, unmerge and undo write them back, so Edit::Merge{anchor,w,h,
  added} is a single symmetric step (undo of merge = unmerge + stash
  restore, no separate cell edits). merge() rejects 1x1, out-of-xlsx-
  bounds, overlapping and >MAX_MERGE_CELLS (100k) spans; insert/delete
  rows/cols shift anchors, grow merges on interior inserts and shrink/
  drop them on deletes (shift_grid remap).
- Merge & Center toolbar toggle next to Borders lights when the
  selection is exactly one merge (click = unmerge); otherwise it merges
  the sel rect. Hidden-content merges get a confirm dialog listing the
  count (merge_confirm field). Rendering: the per-cell loop skips merge
  members; a dedicated pass after borders blanks the whole merge box
  (covering interior grid lines + covered borders), re-draws the
  anchor's borders on the box perimeter, tints on box ∩ selection,
  frames + fill-handles the active merge and either hosts the in-cell
  editor at box size or centers the anchor's text (faux bold/italic
  preserved). A range-frame edge crossing a merge interior gets
  blanked — cosmetic, accepted.
- Click/select on any merge member selects anchor + whole-box range;
  typing/F2 redirects to the anchor. Copy TSV emits "" for covered
  cells (grid shape kept, v1 has no merged-block paste); fill/autofill
  and paste treat merge members as ordinary cells — documented choice,
  content written under a merge stays hidden but survives.
- XLSX: write_sheet calls ws.merge_range per merge BEFORE the cell
  loop so anchor writes win over its styled blanks; loader collects
  <mergeCell ref> into rects and applies them after finish_bulk,
  skipping overlaps/garbage like Excel's tolerant loader. CSV ignores
  merges (data-only). Edit::Merge describe = "merge/unmerge cells".
- Regressions: engine tests for stash/unmerge restore + dependent
  recalc, rejection cases, insert/delete grow-shrink-drop, style
  retention; undo test covering merge+unmerge both directions;
  xlsx tests for mergeCell round-trip and tolerant overlap/malformed
  load. cargo fmt/check/test green (148 tests). Uncommitted.

## Recent work — 2026-12-09
- Backlog 4 DONE: Sheet owns sparse FxHashMap<u32,f32> row_heights with
  row_height / row_heights / set_row_height APIs. ROW_H_PX = 20 default,
  matching Excel's 15pt = 20px; default-valued overrides are removed. Nonfinite/nonpositive heights and
  rows outside XLSX bounds are rejected; valid sizes clamp to 1..546px.
  Height-only rows do not change the used-cell/CSV bounding box.
- Row-header BOTTOM-edge drag uses a 4px zone and ResizeVertical cursor.
  Preview stays separate from Sheet until release, then run_job records one
  begin_batch / record_height / end_batch undo step. Preview remains visible
  while the worker runs; Escape cancels, sheet/tab changes discard it. UI drag
  bounds are 16..546px. Auto-fit intentionally skipped (text measurement).
- RowLayout uses sorted sparse overrides with cumulative f64 height deltas,
  binary-search offset->row lookup and a default-height division fast path.
  Cells, grid lines, headers, selection/ref/fill outlines, click/drag hit tests,
  reveal-selection and PageUp/Down share the same layout. Headers now iterate
  visible rows only, not all 1M rows. Fixed header hit tests use screen-space
  bands so row dragging also works with horizontal scroll.
- Heights travel with Sheet clones/jobs/tab parking and sheet-snapshot undo;
  insert/delete rows shift/drop height overrides; column ops leave them alone.
  Edit::Height stores resize inverse without duplicating the whole sheet.
- XLSX emits per-row ht/customHeight via rust_xlsxwriter, including empty rows;
  loader reads ht on both Start and Empty row tags. Units: points *4/3 -> px,
  px *3/4 -> points. Exported default is ROW_H_PX (20px, writer default was
  already 20px / 15pt = Excel's). Imported files without ht overrides now
  display at the same default Excel uses. rust_xlsxwriter 0.105 quantizes
  heights to whole px even through its point API: fractional heights can
  round-trip to the default and get dropped (19.5px -> 20px); tests use
  non-default-rounding values. CSV, like column widths/styles, remains
  data-only and does not persist layout metadata.
- Added nine regressions: model defaults/validation and structural shifts,
  undo/redo batch and sheet snapshots, tall-row/sparse layout math, worker/tab
  lifecycle, XLSX multi-sheet/empty-row round-trips and ht attribute parsing.
  cargo fmt/check/test: 137 tests pass; existing duplicate #[test] warning
  remains unrelated. Manual GUI drag smoke test not performed. No commits.
- UI chrome font now UI_SZ = 12px (Excel ~9pt) via style_mut text_styles in
  update(): Body/Button/Small/Heading proportional, Monospace 12px. The
  in-cell editor and formula bar TextEdits use an explicit
  FontId::proportional(CELL_PT * PT2PX) so they keep cell-size text instead
  of shrinking with TextStyle::Monospace. egui widgets vertically center
  text in rows/buttons/combos; grid headers already paint CENTER_CENTER.
  HEADER_SZ is now UI_SZ (12px) — col/row header labels draw at chrome
  size, not the 11pt workbook font.
- Backlog 4e DONE: huge-selection guard + cancellable jobs + fast style undo.
  Edit::Cell raws are now Arc<str> aliasing the cell's own Arc (record_style
  no longer clones raw twice per edit); undo_edit/redo_edit skip set_raw
  when old_raw == new_raw, so a 250k-cell restyle undoes without re-parsing
  or recalcing. run_job closures take a third &AtomicBool arg — set up a
  fresh flag per job (job_cancel/job_started fields) and JobDone::cancelled()
  returns sheet/undo None so an abort keeps the pre-job state. Long loops
  poll every ~8192 cells: restyle/clear-fmt/decimals/delete workers, autofill
  steps, paste fields + cut-source clear, sort_range_cancel's collect/apply
  loops, and undo_cancel/redo_cancel between batch entries (aborted edit is
  pushed back; the half-applied clone is discarded anyway).
- Style/clear-format/decimals/Delete moved OFF the UI thread into
  restyle_apply/clear_fmt_apply/delete_apply/decimals_apply workers
  iterating (c0,c1,r0,r1) directly — sel_cells() is gone, nothing
  materializes a CellRef per cell before the guard. HUGE_SEL = 1M gates
  restyle_sel, clear_fmt, bump_decimals, delete_sel, autofill (step count),
  paste (field count) and the Sort button; over the gate a "Large
  selection" modal offers Used range only (used_sel_range() = sel ∩
  used+1 margin, None disables the button) / Continue anyway / Cancel,
  then finish_big replays a BigOp. While busy the update loop
  request_repaint_after(150ms) — otherwise no frames fire mid-job — and a
  "Working… [Cancel]" Area shows after 300ms. Paste's used-only cap limits
  written rows/cols; Fill clamps the target cell. Note: the modal itself
  can't be unit-tested (egui); regressions cover range_cells, the
  used-range clamp incl. no-overlap -> None, style-only undo (raw-free
  cells stay cell-free — the old set_raw("") removed styled-empty cells),
  and undo_cancel stack consistency. Copy of a huge selection still
  materializes sel_tsv/sel_styles — out of scope. cargo fmt/check/test:
  142 tests pass.

- Backlog 0e DONE: & string concatenation via Expr::Concat. Left-associative
  parser layer between arithmetic and comparison: A1&B1+C1 -> A1&(B1+C1).
  Evaluation joins operand display() strings, like CONCAT; errors propagate
  left-to-right before string conversion. Empty cells contribute empty text.
- Concat participates in refs, copy/fill shifting, underflow checks, structural
  adjustment, sheet retargeting and parenthesized to_source round-trips.
  Ref outlines use parsed ASTs, not raw scanning: ref_spans now recurses into
  Concat. App regression also verifies F4 anchor cycling and copy/fill helpers.
- Updated README, SPEC grammar and About/help text. Added four engine, two
  parser and one app regressions: types/empty/Unicode, precedence, errors,
  round-trip/reference transformations, and VLOOKUP(O63&"*";A1:C3;3;FALSE).
  Fixed #REF! lexing after Unicode text to use character rather than byte
  offsets, exercised by a concat/error regression.
- cargo fmt/check/test passed: 128 tests. Existing duplicated #[test] warning
  remains unrelated. No commits made.

- Backlog 0d DONE: INT(x) floors toward -infinity (not truncation), one arg,
  as_num coercion and error propagation like ROUND. CEILING/FLOOR take two
  args, validate both as_num, and reject zero significance with #ERR!.
- Chosen SIMPLE sign rule per task's explicit magnitude formula, not full
  legacy Excel sign semantics: normalize significance to abs(sig) for BOTH
  positive and negative sig, for either x sign. CEILING = ceil(abs(x)/step)
  * step with x sign restored (away from zero); FLOOR uses floor (toward zero).
  Thus CEILING(-2.1;1) = CEILING(-2.1;-1) = -3, FLOOR both = -2.
  INT(-2.1) = -3. This deliberately differs from Excel variants that round
  negative x toward zero for positive significance. Nonfinite CEILING/FLOOR
  inputs/results -> #ERR!; an overflowing quotient from tiny sig returns x.
- Exact anchored formula =-INT(-$D3*(1+E3)/$H$1)*$H$1 tested with D3=5,
  E3=0,H1=1 -> 5, plus recalculation with fractional values/significance.
  Four regressions cover both signs, fractional/negative significance, exact
  multiples/zero, coercion, arity and error propagation. cargo fmt/check/test
  passed: 121 tests; existing duplicate #[test] warning remains unrelated.
  No commits made.

- Backlog 0c DONE: ROUNDUP / ROUNDDOWN added beside ROUND, which is unchanged.
  Accept one or two arguments; omitted digits -> 0, fractional digits truncate
  toward zero. Scale magnitude by 10^digits, ceil (up) or trunc (down), restore
  sign; negative digits round tens/hundreds. Both use as_num / propagate_or,
  matching ROUND coercion and preserving argument errors; bad arity -> #ERR!.
- Scaling guards preserve values at excessive positive precision (including
  overflowing scales/products), keep zero, and avoid NaN from zero scales.
  Unrepresentable rounded magnitudes/nonfinite inputs -> #ERR!; very negative
  precisions yield signed zero for ROUNDDOWN, #ERR! for nonzero ROUNDUP.
- Four regressions cover signs, half cases, positive/zero/negative/fractional
  and omitted digits, large precision no-op, coercion, errors and arity.
  cargo fmt/check/test passes: 117 tests; existing duplicate #[test] warning
  remains unrelated. No commits made.

- Added the actual GS formula pattern:
  IFERROR(MATCH(L123;$A:$A;0);MATCH(TRUE;ARRAYFORMULA(ISBLANK(A1:A10511));0)).
  MATCH returns 1-based positions, first exact hit (case-insensitive text,
  */? wildcards), #N/A if absent; 1/default and -1 modes choose last qualifying
  <= / >= entry in the supplied sorted vector. Invalid arity/modes -> #ERR!;
  two-dimensional lookup ranges -> #N/A. Values retain type for comparisons.
- ISBLANK uses LOCAL raw cell contents, so styled empty cells count blank,
  but formulas returning "" or Empty/errors do not. MATCH streams this
  predicate over a range, with or without the ARRAYFORMULA wrapper; no array
  Value or general spill engine was added. ARRAYFORMULA is transparent for
  scalar evaluation; ISBLANK on a multi-cell range outside MATCH is #ERR!.
  External-sheet blank checks use cached values (raw identities unavailable).
- New Expr::ColumnRange supports A:D / $A:$A / named-sheet columns, including
  source serialization, column shifts, local insert/delete and sheet rename.
  Whole columns do not expand via Expr::refs (avoids million-cell lists for
  UI consumers). Evaluation bounds them to used rows plus a trailing blank,
  capped at Excel row 1048576; explicit finite ranges retain their full bounds.
  Shared range_box also enables whole columns in VLOOKUP/HLOOKUP, aggregates,
  and local SUMIF/COUNTIF. No general array transformation support yet.
- Added six engine regressions, full-column parser/serialization/anchor tests
  and XLSX round-trip for the actual formula. Existing-match, first blank,
  no blank in all 10511 entries, and recalculation paths pass. cargo fmt,
  cargo check, cargo test: 113 tests pass; existing duplicate #[test] warning
  remains unrelated. Rebuild/restart and reload workbook to use source fixes.

- Real GS QUERY wrapper follow-up: exact user formula with Cyrillic sheet
  name and escaped quotes reproduced a parse error (expected ';' or ')'),
  before IFERROR could evaluate. Lexer now decodes Excel doubled quotes
  inside string literals; Expr::Str::to_source doubles quotes again, keeping
  copy/fill/structural serialization and XLSX reload safe. QUERY text stays
  opaque (not parsed/executed); the exact wrapper returns numeric 1380.
- Added exact-formula engine/XLSX regressions, string decode/serialize/shift
  tests and malformed string rejection tests. cargo fmt/check/test passes:
  105 tests; duplicate test-attribute warning remains unrelated. Source changes
  require rebuilding/restarting the app and reloading the original workbook.

- Backlog 0a DONE: lazy IFERROR(v;fallback) evaluates fallback only when v
  evaluates to Value::Error; otherwise returns the original typed value.
  ISERROR(v) returns a boolean without propagating the evaluated error.
  Both reject incorrect argument counts with #ERR!.
- Regressions first reproduced IFERROR -> #NAME? and dotted-name parse failure
  (bad number .). Word lexer now accepts dots, so __xludf.DUMMYFUNCTION and
  _xlfn.UNKNOWN parse and intentionally evaluate to #NAME?, caught by IFERROR.
  IFERROR(__xludf.DUMMYFUNCTION("...");1440) returns numeric 1440; quoted
  fallback "1440" stays text. QUERY and DUMMYFUNCTION remain unimplemented.
- Five engine regressions cover typed success values, lazy/error fallback,
  reference recalculation, error varieties, arity, dotted export names and
  ISERROR. cargo fmt/check/test passed: 101 tests. Existing duplicate #[test]
  warning in tests/formula.rs remains unrelated.

- Sort range DONE: toolbar Sort... is enabled for a multi-cell selection
  while not editing/busy. Dialog captures the selected rectangle, offers an
  in-range column letter and ascending/descending; all rows are included
  (no header detection). Close/X or Esc dismisses; workbook/tab changes
  close it. Range remains the captured box if grid selection changes.
- src/sort.rs::sort_range snapshots evaluated keys before writing. Ascending
  order: Number (numeric), Text (Unicode lowercase), Bool (false/true), Date
  (chronological), Blank (Empty or empty text), Error. Thus blanks sink below
  ordinary values and errors remain last. Desc reverses the comparator,
  including type groups; stable sort retains tie order in either direction.
- Sparse source cells (raw + optional style, including styled blanks) move
  together by row inside the box. Old occupied destinations are cleared;
  out-of-range raw/style stay untouched. One run_job / one begin_batch +
  end_batch via UndoStack records both content and style, so one undo restores
  the entire sort. Values recalculate normally; already-sorted/no-op sorts
  do not dirty the workbook or add undo history.
- Formula raw text is moved VERBATIM, with no internal ref remapping. Known
  Excel divergence: references FROM outside the sorted box are NOT retargeted
  to follow moved data; they keep their addresses and may evaluate differently.
- Added nine tests/sort.rs cases plus an app worker/undo regression. cargo
  fmt/check/test and git diff --check pass: 96 tests. Existing duplicated
  #[test] warning in tests/formula.rs remains. GUI not manually exercised.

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
0a. IFERROR(v;fallback) DONE — lazy fallback catches unsupported GS export
   functions. ISERROR(v) also implemented. Dotted __xludf.* / _xlfn.* names
   parse; unknown functions remain #NAME? until caught. QUERY is out of scope.
   Both `&` concat and full-column `A:D` refs are now supported.
0b. MATCH / ISBLANK / ARRAYFORMULA(ISBLANK(range)) lookup pattern DONE.
   Whole-column references supported; general array/spill formulas remain out
   of scope.
0c. ROUNDUP / ROUNDDOWN DONE — away from / toward zero; optional digits
   default to 0 and truncate toward zero; negative precisions supported.
0d. INT / CEILING / FLOOR DONE — floor toward -inf for INT; magnitude-based
   away/toward-zero CEILING/FLOOR using abs(sig), zero sig -> #ERR!.
   See Recent work for chosen sign rule and Excel compatibility limitation.
0e. & string-concat operator DONE — display-string conversion, arithmetic >
   concat > comparison precedence, source/ref transforms and outlines tested.
1. More functions — `SUMIF`/`COUNTIF`/`TODAY`/`YEAR`/`MONTH`/`DAY` DONE.
   `MEDIAN`, `VLOOKUP`/`HLOOKUP`, `TEXT`, `LEFT`/`RIGHT`/`MID`,
   `NOW`, scalar `CONCAT` DONE. Optional follow-up: CONCAT range arguments.
2. Find & replace (`Ctrl+F`) DONE — toolbar, raw search, wrapping navigation,
   single/all replacement with undo. Optional follow-up: whole-cell mode.
3. Sort range DONE — stable evaluated-key row sort, toolbar dialog, one undo
   batch. Optional follow-up: header row exclusion/multiple keys.
4. Row heights DONE — sparse Sheet metadata, bottom-edge resize/preview,
   worker-batched undo, shared variable-height grid geometry and XLSX ht
   round-trip. Auto-fit skipped; fractional exports quantize to whole pixels.
4a. Cell borders DONE — Copy `Option<BorderSet>` of four
    `Option<BorderEdge>` sides (Thin/Medium/Thick + optional color),
    visible-cell paint pass after the range frame, Borders dropdown
    (All/Outside/Thick outside/Bottom/None) via a position-aware worker +
    BigOp replay, xlsx borders/borderId round-trip. No border color picker
    yet; shared edges don't resolve a winner.
4b. Merge & Center DONE — `merges` anchor->Merged{w,h,saved} +
    `covered` index on Sheet; merge stashes covered raws so unmerge/
    undo restores them (Excel drops them permanently — ours doesn't).
    Toolbar toggle next to Borders unmerges exact-selection merges,
    confirm dialog counts hidden content otherwise. Covered cells skip
    paint/input; a post-borders pass blanks the box, re-draws anchor
    borders/centered text/selection. Click+typing map to the anchor.
    Copy emits "" for covered cells (no merged-block paste); autofill
    writes hidden cells normally. xlsx <mergeCell> round-trip via
    merge_range + tolerant parse; CSV ignores. Edit::Merge one-step
    undo. Max span MAX_MERGE_CELLS=100k; merges shift/grow/shrink/drop
    on row/col ops.
4c. Status-bar selection stats DONE — `Sheet::sel_stats(&[rects])`
    iterates the sparse cell map once (O(#cells), not rect area), so
    whole-column selections cost the same as small ones; overlapping
    rects can't double-count and covered merge members are skipped.
    Count = every non-empty cell; Sum/Avg see Number+Date only (text
    and bools count like Excel's range SUM ignores them); a cell not
    yet recalced (set_raw_bulk) falls back to `literal_value` on its
    raw. App caches into `stats` keyed on (sel_anchor, selected,
    sheet_rev) — `sheet_rev` bumps at every sheet swap/set_extern —
    and draws right-aligned "Avg: X Count: N Sum: Y" whenever the
    selection holds >=1 non-empty cell (Excel semantics, single cell
    included); the old 20k-cell inline Count/Sum block is gone.
    Three engine regressions in tests/engine.rs.
4d. Document tabs DONE — `DocTab` parks {sheet, undo, col_widths, tabs,
    active_tab, sel, sel_anchor, scroll, last_sel, file_path, dirty,
    bar_buf, find_hits, find_dirty, untitled, sheet_rev}; the ACTIVE
    doc lives on SheetApp's flat fields and swaps via park_doc/
    unpark_doc (SheetTab pattern — no self.doc() rename). Strip sits
    between the sheet tabs and status bar (later-declared
    TopBottomPanel::bottom stacks ABOVE earlier ones): file name or
    "Untitled N" (untitled_count never reuses N), '*' on dirty, frameless
    [×] + context-menu Close. New parks current and opens fresh —
    Confirm::New/Open are GONE (nothing is replaced); Open reuses the
    pristine single doc else opens a new tab; [×] on a dirty doc
    switches it in and prompts via Confirm::CloseDoc. Window close
    prompts dirty parked docs one at a time (switch_doc + Confirm::Exit).
    Switch/close BLOCKED while busy: run_job clones sheet+undo into the
    worker and poll_job lands JobDone on the LIVE fields — no result
    tagging needed, the busy gate is the fix. Same latent race existed
    in switch_tab/delete_tab (commit() queues a worker, then the swap
    ran anyway): both now re-check busy after commit. Doc switches
    DISCARD the in-cell edit (reset_doc_transients) — committing would
    route the worker's result to the wrong doc. sheet_rev is parked
    per-doc and stats_key reset on doc ops (4c cache can't alias).
    Keys read FIRST in update() via input_mut().consume_key before any
    widget exists: Ctrl+Tab/Ctrl+Shift+Tab docs, Ctrl+PgDn/PgUp and
    Ctrl+` sheets (Shift+` = backward). clip/pick_*/find_text stay
    app-global. Pitfall: the IDE's open app.rs buffer repeatedly
    REVERTED scattered edit regions mid-task — re-apply and verify on
    disk when app.rs is open in the IDE. First-use fixes: the strip
    called close_doc INSIDE `for i in 0..docs.len()` — the fixed range
    then visited dead indices (panic in doc_title at docs[i]); clicks
    are now collected and applied after the loop. close_doc_now used
    to unpark_doc unconditionally, so closing a PARKED doc overwrote
    the live doc's fields with the neighbour's state (data loss); it
    now only unparks when the active doc was removed, else just
    adjusts active_doc. doc_title/doc_dirty use docs.get(i) so a stale
    Confirm::CloseDoc index can't OOB. Rapid-open hang fixes:
    open_doc during a job now QUEUES paths (pending_opens VecDeque,
    drained one per completion in update) instead of dropping them;
    Working overlay Cancel now calls detach_job (drops job_rx so the
    worker's send lands nowhere) — flag-aware loops still abort early,
    uninterruptible loads finish detached and get discarded;
    set_extern (O(cells) snapshot+recalc) moved into the load worker
    so poll_job's book path keeps only cheap resets; sel_stats has a
    1x1 fast path (direct lookup) so clicking a big sheet no longer
    scans every cell. Toolbar New button removed (doc strip "+").
    7 app regressions; 164 tests.
    Load OOM (the "freeze" = WerFault capturing a dump on alloc-abort,
    seen at 3.4GB): the xlsx loader buffered EVERY cell in a pending
    Vec — now cells apply at </c>, only shared-formula followers defer;
    ctype is a u8 code; v_text moves instead of cloning; self-closing
    <f t="shared" si="n"/> (Excel's actual follower form) now records
    shared_si so follower formulas restore (previously dead code — the
    start-tag path never saw it) with the cached <v> as fallback.
    csv load_string no longer copies the whole file to strip \r —
    quoted fields skip CR per char, unquoted borrow or rebuild.
    ATTEMPTED & REVERTED: gating set_extern's snapshot on formulas
    containing '!' — unsound, ! refs can be typed after the map was
    built and eval can't lazily rebuild it (broke 3 engine tests).
    CONFIRMED root cause of the "still freezes" report: a 1M-row CSV
    whose every cell is =A{prev}+1 overflows even the 1GiB recalc
    thread stack (STATUS_STACK_OVERFLOW → WerFault suspends → frozen
    window, no panic log). FIX: recalc now walks Expr::Cell edges with
    an explicit heap work stack (eval_order, iterative post-order DFS)
    and evaluates in deps-first order — every cell read becomes a memo
    hit so eval_cell recursion only spans the expression tree. Second
    loop resolves literals/parse-errors/stragglers in O(1). The 1GiB
    thread stays as a safety net for chains pulled sideways through
    range reads (evaluated out of order) — a range depending on a
    million-deep chain can still recurse. cell_deps collects Expr::Cell
    refs only (ranges/sheet refs don't chain-recurse). Regression:
    csv_io::deep_dependency_chain_no_stack_overflow (1M rows, ~10s
    release). open_doc dedupes: re-opening a file that's already in a
    doc tab focuses it instead of loading a second copy (live doc's
    path is self.file_path — its docs slot is a placeholder; parked
    docs keep theirs); repeat picks while busy queue once, and the
    queued status names the file + count instead of appending onto
    itself ("… queued (1) queued (2)").
    Doc strip UX: hidden entirely when docs.len()==1 (a lone Untitled
    is just "the window"; its × only reset it to Untitled N+1 anyway,
    and the strip/context-menu are the only close_doc entries). With
    2+ docs: per-tab × icons gone — ONE right-aligned × closes the
    ACTIVE doc; per-tab context-menu Close stays for non-active docs.
    Window title now uses doc_title (was literal "Sheet" fallback for
    untitled docs): "Untitled 23 — RustSheet", "*name" when dirty.
    166 tests.
4e. DONE — huge-selection guard + cancellable jobs + fast style undo.
    Shipped: >1M-cell gate with Used-range-only/Continue/Cancel modal
    (pending_big: Option<BigOp>, finish_big, used_sel_range); worker-
    based style/clear/decimals/delete with cancel polling; Arc<AtomicBool>
    through run_job (3rd closure arg) + Working overlay; Arc<str> raws in
    Edit::Cell; set_raw skipped when raw unchanged. Residual risk: past
    the gate a 702M-cell apply still materializes per-cell entries —
    the real fix is 4f's row/column style defaults. Copy/cut paths
    (sel_tsv/sel_styles) still materialize per-cell on huge selections.
4f. DONE — column/row style defaults (retires 4e's residual). Sheet
    keeps sparse row_styles/col_styles maps; style() resolves per-field
    cell > row > column > default via Style::layered_over — the bool
    fields (bold/italic) have no "unset" state so they OR through the
    chain (a cell can't un-bold a bold row; Excel's b="0" can't be
    expressed — documented divergence). cell_style() is the raw layer
    for writers (restyle bases, undo, xlsx cells); style() is resolved
    for paint/display_fmt/toolbar/sel_styles/xlsx merge anchors.
    app.rs line_sel() detects header-click selections (r0=0&&r1=
    VISIBLE_ROWS-1 => Cols, c0=0&&c1=VISIBLE_COLS-1 => Rows) and routes
    restyle/borders/clear-fmt/decimals/delete to per-line workers that
    write ONE record per line in one batch — no >1M modal, no per-cell
    materialization. Border ops on lines keep only along-axis edges
    (Outside on cols = left/right of first/last); All/Clear also sweep
    occupied cells in scope (sparse iter_cells, not area). Undo:
    Edit::RowStyle/ColStyle. shift_grid remaps both maps on insert/
    delete. XLSX: <col style> and <row s customFormat> round-trip via
    set_column_format/set_row_format. Pitfalls: rust_xlsxwriter merges
    col format+width into one <col> (order irrelevant); row s without
    customFormat means "default for NEW cells" not a row record — only
    honored when customFormat is set. Ctrl+A still selects the USED
    range (Cells path + gate), not the full grid. 172 tests.
5. Freeze panes — split cell band into quadrants over existing scroll
6. Named ranges — name->range map resolved in parser
7. AutoFilter — header dropdown + hidden-row set
8. Conditional formatting — paint-time style rules
9. Charts — egui_plot widget over a selected range
10. AI assist (opt-in, Gemini API key like JoulesTracker) — ureq +
    serde_json only, call inside run_job so UI stays responsive; key from
    GEMINI_API_KEY env / settings field, feature hidden when unset.
    Scope: NL->formula (verify parse_formula on the reply before
    inserting), explain-formula for the active cell, optional AI fill by
    example later. App stays fully functional offline
