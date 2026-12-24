use crate::ui::icons::{ToolbarAction, icon_button};
use eframe::egui;
use rustsheet::csv_io;
use rustsheet::engine::{SelStats, Sheet};
use rustsheet::find::{Search, next_hit};
use rustsheet::formula::parse_formula;
use rustsheet::model::{BorderEdge, BorderSet, BorderWeight, CellRef, Style, Value};
use rustsheet::sort::sort_range_cancel;
use rustsheet::undo::UndoStack;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const ROW_H: f32 = rustsheet::model::ROW_H_PX;
const COL_W: f32 = rustsheet::model::COL_W_PX;
const HEADER_H: f32 = 24.0;
const HEADER_W: f32 = 60.0;
const VISIBLE_COLS: u32 = 702;
const VISIBLE_ROWS: u32 = 1_000_000;
/// scrollbar strip width (classic, always-on layout)
const SB_W: f32 = 12.0;
/// Selections bigger than this ask before mutating — select-all is
/// ~702M cells and materializing a CellRef/edit per cell is the 32GB
/// blowup seen in the wild.
const HUGE_SEL: u64 = 1_000_000;

/// Cells in a selection rectangle — counted BEFORE any per-cell Vec
/// is materialized (that allocation is the blowup the guard prevents).
fn range_cells(c0: u32, c1: u32, r0: u32, r1: u32) -> u64 {
    (c1 - c0 + 1) as u64 * (r1 - r0 + 1) as u64
}

/// (tooltip, rgb) for one palette swatch.
type NamedColor = (&'static str, [u8; 3]);

/// Excel theme grid — 10 columns × 6 rows, column-major, light→dark.
/// Names match Excel's tooltips.
const THEME_GRID: &[&[NamedColor]] = &[
    &[
        ("White, Background 1", [255, 255, 255]),
        ("White - Shade 1", [242, 242, 242]),
        ("White - Shade 2", [216, 216, 216]),
        ("White - Shade 3", [191, 191, 191]),
        ("White - Shade 4", [165, 165, 165]),
        ("White - Shade 5", [127, 127, 127]),
    ],
    &[
        ("Black - Shade 1", [127, 127, 127]),
        ("Black - Shade 2", [89, 89, 89]),
        ("Black - Shade 3", [63, 63, 63]),
        ("Black - Shade 4", [38, 38, 38]),
        ("Black - Shade 5", [12, 12, 12]),
        ("Black, Text 1", [0, 0, 0]),
    ],
    &[
        ("Tan, Background 2", [238, 236, 225]),
        ("Tan - Shade 1", [221, 217, 195]),
        ("Tan - Shade 2", [196, 189, 151]),
        ("Tan - Shade 3", [147, 137, 83]),
        ("Tan - Shade 4", [73, 68, 41]),
        ("Tan - Shade 5", [29, 27, 16]),
    ],
    &[
        ("Dark Blue - Shade 1", [198, 217, 240]),
        ("Dark Blue - Shade 2", [141, 179, 226]),
        ("Dark Blue - Shade 3", [84, 141, 212]),
        ("Dark Blue, Text 2", [31, 73, 125]),
        ("Dark Blue - Shade 4", [23, 54, 93]),
        ("Dark Blue - Shade 5", [15, 36, 62]),
    ],
    &[
        ("Blue - Shade 1", [219, 229, 241]),
        ("Blue - Shade 2", [184, 204, 228]),
        ("Blue - Shade 3", [149, 179, 215]),
        ("Blue, Accent 1", [79, 129, 189]),
        ("Blue - Shade 4", [54, 96, 146]),
        ("Blue - Shade 5", [36, 64, 97]),
    ],
    &[
        ("Red - Shade 1", [242, 220, 219]),
        ("Red - Shade 2", [229, 185, 183]),
        ("Red - Shade 3", [217, 150, 148]),
        ("Red, Accent 2", [192, 80, 77]),
        ("Red - Shade 4", [149, 55, 52]),
        ("Red - Shade 5", [99, 36, 35]),
    ],
    &[
        ("Olive Green - Shade 1", [235, 241, 221]),
        ("Olive Green - Shade 2", [215, 227, 188]),
        ("Olive Green - Shade 3", [195, 214, 155]),
        ("Olive Green, Accent 3", [155, 187, 89]),
        ("Olive Green - Shade 4", [118, 146, 60]),
        ("Olive Green - Shade 5", [79, 97, 40]),
    ],
    &[
        ("Purple - Shade 1", [229, 224, 236]),
        ("Purple - Shade 2", [204, 193, 217]),
        ("Purple - Shade 3", [178, 162, 199]),
        ("Purple, Accent 4", [128, 100, 162]),
        ("Purple - Shade 4", [95, 73, 122]),
        ("Purple - Shade 5", [63, 49, 81]),
    ],
    &[
        ("Aqua - Shade 1", [219, 238, 243]),
        ("Aqua - Shade 2", [183, 221, 232]),
        ("Aqua - Shade 3", [146, 205, 220]),
        ("Aqua, Accent 5", [75, 172, 198]),
        ("Aqua - Shade 4", [49, 133, 155]),
        ("Aqua - Shade 5", [32, 88, 103]),
    ],
    &[
        ("Orange - Shade 1", [253, 234, 218]),
        ("Orange - Shade 2", [251, 213, 181]),
        ("Orange - Shade 3", [249, 192, 144]),
        ("Orange, Accent 6", [247, 150, 70]),
        ("Orange - Shade 4", [227, 108, 9]),
        ("Orange - Shade 5", [151, 72, 6]),
    ],
];
/// Excel's "Standard Colors" row.
const STANDARD_ROW: &[NamedColor] = &[
    ("Dark Red", [192, 0, 0]),
    ("Red", [255, 0, 0]),
    ("Orange", [255, 192, 0]),
    ("Yellow", [255, 255, 0]),
    ("Light Green", [146, 208, 80]),
    ("Green", [0, 176, 80]),
    ("Light Blue", [0, 176, 240]),
    ("Blue", [0, 112, 192]),
    ("Dark Blue", [0, 32, 96]),
    ("Purple", [112, 48, 160]),
];

/// Small palette cell — clicked means "use this color".
fn palette_swatch(ui: &mut egui::Ui, tip: &str, c: [u8; 3]) -> bool {
    let (rc, rr) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::click());
    ui.painter()
        .rect_filled(rc, 1.0, egui::Color32::from_rgb(c[0], c[1], c[2]));
    ui.painter().rect_stroke(
        rc,
        1.0,
        egui::Stroke::new(1.0, egui::Color32::from_gray(170)),
        egui::StrokeKind::Inside,
    );
    rr.on_hover_text(tip).clicked()
}

/// Minimal color picker: R/G/B byte fields, a saturation/value square
/// and a hue slider — the same widgets egui's `color_picker_color32`
/// renders, minus its U8/📋 row buttons so the field row stays compact.
/// `id` keys a persisted HsvaGamma so hue survives pure grays.
fn sheet_color_picker(ui: &mut egui::Ui, id: egui::Id, rgb: &mut [u8; 3]) -> bool {
    use egui::ecolor::HsvaGamma;
    const N: u32 = 16; // gradient mesh resolution

    fn contrast(c: egui::Color32) -> egui::Color32 {
        if egui::Rgba::from(c).intensity() >= 0.4 {
            egui::Color32::from_gray(30)
        } else {
            egui::Color32::WHITE
        }
    }

    fn slider_1d(
        ui: &mut egui::Ui,
        value: &mut f32,
        color_at: impl Fn(f32) -> egui::Color32,
    ) -> egui::Response {
        let size = egui::vec2(ui.spacing().slider_width, ui.spacing().interact_size.y);
        let (rect, r) = ui.allocate_at_least(size, egui::Sense::click_and_drag());
        if let Some(p) = r.interact_pointer_pos() {
            *value = egui::remap_clamp(p.x, rect.left()..=rect.right(), 0.0..=1.0);
        }
        if ui.is_rect_visible(rect) {
            let vis = ui.style().interact(&r);
            let mut mesh = egui::Mesh::default();
            for i in 0..=N {
                let t = i as f32 / N as f32;
                let c = color_at(t);
                let x = egui::lerp(rect.left()..=rect.right(), t);
                mesh.colored_vertex(egui::pos2(x, rect.top()), c);
                mesh.colored_vertex(egui::pos2(x, rect.bottom()), c);
                if i < N {
                    mesh.add_triangle(2 * i, 2 * i + 1, 2 * i + 2);
                    mesh.add_triangle(2 * i + 1, 2 * i + 2, 2 * i + 3);
                }
            }
            ui.painter().add(egui::Shape::mesh(mesh));
            ui.painter()
                .rect_stroke(rect, 0.0, vis.bg_stroke, egui::StrokeKind::Inside);
            let x = egui::lerp(rect.left()..=rect.right(), *value);
            let r2 = rect.height() / 4.0;
            let c = color_at(*value);
            ui.painter().add(egui::Shape::convex_polygon(
                vec![
                    egui::pos2(x, rect.center().y),
                    egui::pos2(x + r2, rect.bottom()),
                    egui::pos2(x - r2, rect.bottom()),
                ],
                c,
                egui::Stroke::new(vis.fg_stroke.width, contrast(c)),
            ));
        }
        r
    }

    fn slider_2d(
        ui: &mut egui::Ui,
        xv: &mut f32,
        yv: &mut f32,
        color_at: impl Fn(f32, f32) -> egui::Color32,
    ) -> egui::Response {
        let size = egui::Vec2::splat(ui.spacing().slider_width);
        let (rect, r) = ui.allocate_at_least(size, egui::Sense::click_and_drag());
        if let Some(p) = r.interact_pointer_pos() {
            *xv = egui::remap_clamp(p.x, rect.left()..=rect.right(), 0.0..=1.0);
            *yv = egui::remap_clamp(p.y, rect.bottom()..=rect.top(), 0.0..=1.0);
        }
        if ui.is_rect_visible(rect) {
            let vis = ui.style().interact(&r);
            let mut mesh = egui::Mesh::default();
            for xi in 0..=N {
                for yi in 0..=N {
                    let xt = xi as f32 / N as f32;
                    let yt = yi as f32 / N as f32;
                    let x = egui::lerp(rect.left()..=rect.right(), xt);
                    let y = egui::lerp(rect.bottom()..=rect.top(), yt);
                    mesh.colored_vertex(egui::pos2(x, y), color_at(xt, yt));
                    if xi < N && yi < N {
                        let tl = yi * (N + 1) + xi;
                        mesh.add_triangle(tl, tl + 1, tl + N + 1);
                        mesh.add_triangle(tl + 1, tl + N + 1, tl + N + 2);
                    }
                }
            }
            ui.painter().add(egui::Shape::mesh(mesh));
            ui.painter()
                .rect_stroke(rect, 0.0, vis.bg_stroke, egui::StrokeKind::Inside);
            let x = egui::lerp(rect.left()..=rect.right(), *xv);
            let y = egui::lerp(rect.bottom()..=rect.top(), *yv);
            let c = color_at(*xv, *yv);
            ui.painter().circle(
                egui::pos2(x, y),
                rect.width() / 120.0,
                c,
                egui::Stroke::new(vis.fg_stroke.width, contrast(c)),
            );
        }
        r
    }

    let hsv_id = id.with("hsv");
    let cur = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    let (mut hsvag, seen): (HsvaGamma, [u8; 3]) = ui
        .ctx()
        .data_mut(|d| d.get_temp(hsv_id))
        .unwrap_or((HsvaGamma::from(cur), *rgb));
    if seen != *rgb {
        hsvag = HsvaGamma::from(cur);
    }
    let mut changed = false;

    // RGB byte fields — no mode toggle, no copy button
    ui.horizontal(|ui| {
        for (i, prefix) in ["R ", "G ", "B "].iter().enumerate() {
            changed |= ui
                .add(egui::DragValue::new(&mut rgb[i]).speed(0.5).prefix(*prefix))
                .changed();
        }
    });
    if changed {
        hsvag = HsvaGamma::from(egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
    }

    let opaque = HsvaGamma { a: 1.0, ..hsvag };
    let prev = hsvag;
    slider_2d(ui, &mut hsvag.s, &mut hsvag.v, |s, v| {
        HsvaGamma { s, v, ..opaque }.into()
    });
    slider_1d(ui, &mut hsvag.h, |h| {
        HsvaGamma {
            h,
            s: 1.0,
            v: 1.0,
            a: 1.0,
        }
        .into()
    });
    // compare values, not Response::changed() — a bare
    // allocate_at_least response doesn't reliably set it
    if hsvag.s != prev.s || hsvag.v != prev.v || hsvag.h != prev.h {
        changed = true;
    }
    if changed {
        let c = egui::Color32::from(hsvag).to_srgba_unmultiplied();
        *rgb = [c[0], c[1], c[2]];
    }
    ui.ctx().data_mut(|d| d.insert_temp(hsv_id, (hsvag, *rgb)));
    changed
}

struct SortDialog {
    range: (u32, u32, u32, u32),
    key_offset: u32,
    descending: bool,
}

#[derive(Clone, Copy)]
struct RowResize {
    row: u32,
    original: f32,
    height: f32,
    origin_y: f32,
    committed: bool,
}

struct RowLayout {
    overrides: Vec<(u32, f32, f64)>,
}

impl RowLayout {
    fn new(sheet: &Sheet, preview: Option<(u32, f32)>) -> Self {
        let mut heights: Vec<_> = sheet
            .row_heights()
            .iter()
            .filter(|(row, _)| **row < VISIBLE_ROWS)
            .map(|(&row, &height)| (row, height))
            .collect();
        if let Some((row, height)) = preview.filter(|(row, _)| *row < VISIBLE_ROWS) {
            heights.retain(|(r, _)| *r != row);
            heights.push((row, height));
        }
        heights.sort_unstable_by_key(|(row, _)| *row);
        let mut delta = 0.0;
        let overrides = heights
            .into_iter()
            .map(|(row, height)| {
                delta += (height - ROW_H) as f64;
                (row, height, delta)
            })
            .collect();
        Self { overrides }
    }

    fn top64(&self, row: u32) -> f64 {
        let index = self.overrides.partition_point(|(r, _, _)| *r < row);
        let extra = index
            .checked_sub(1)
            .map(|i| self.overrides[i].2)
            .unwrap_or(0.0);
        row as f64 * ROW_H as f64 + extra
    }

    fn top(&self, row: u32) -> f32 {
        self.top64(row) as f32
    }

    fn height(&self, row: u32) -> f32 {
        self.overrides
            .binary_search_by_key(&row, |(r, _, _)| *r)
            .map(|i| self.overrides[i].1)
            .unwrap_or(ROW_H)
    }

    fn row_at(&self, y: f32) -> u32 {
        if self.overrides.is_empty() {
            return ((y.max(0.0) / ROW_H) as u32).min(VISIBLE_ROWS - 1);
        }
        let (mut lo, mut hi) = (0, VISIBLE_ROWS);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.top64(mid + 1) <= y.max(0.0) as f64 {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo.min(VISIBLE_ROWS - 1)
    }

    fn visible(&self, offset: f32, height: f32) -> std::ops::Range<u32> {
        let first = self.row_at(offset);
        if height <= 0.0 {
            return first..first;
        }
        let bottom = offset + height;
        let last = self.row_at(bottom);
        let end = if self.top(last) < bottom {
            last + 1
        } else {
            last
        };
        first..end.min(VISIBLE_ROWS)
    }

    fn bottom_edge(&self, y: f32) -> Option<u32> {
        let row = self.row_at(y);
        [Some(row), row.checked_sub(1)]
            .into_iter()
            .flatten()
            .filter(|r| (self.top(r + 1) - y).abs() < 4.0)
            .min_by(|a, b| {
                (self.top(a + 1) - y)
                    .abs()
                    .total_cmp(&(self.top(b + 1) - y).abs())
            })
    }
}

pub struct SheetApp {
    sheet: Sheet,
    undo: UndoStack,
    selected: CellRef,
    /// range-selection anchor — equals `selected` for a single cell;
    /// Shift+click/drag keeps it while `selected` becomes the focus
    sel_anchor: CellRef,
    /// click-drag range selection in progress over the cells band
    sel_drag: bool,
    /// a drag-release still fires `clicked()` — swallow the click that
    /// ends a range selection so it doesn't collapse/edit
    suppress_click: bool,
    /// in-cell editor state
    editing: bool,
    edit_buf: String,
    /// formula-bar buffer mirrors selected raw
    bar_buf: String,
    /// formula-bar TextEdit has focus — drives ref-box highlighting
    bar_focus: bool,
    file_path: Option<PathBuf>,
    status: String,
    /// per-column pixel widths, draggable via header separators
    col_widths: Vec<f32>,
    /// manual scroll offset in content pixels
    scroll: egui::Vec2,
    /// column being resized: (index, width at drag start) — the start
    /// width becomes the undo record's `old` when the drag releases
    resize_col: Option<(usize, f32)>,
    resize_row: Option<RowResize>,
    /// right-click popup over a header: (screen pos, row/col index, is_row)
    grid_menu: Option<(egui::Pos2, u32, bool)>,
    /// header drag-select: 0 none, 1 column headers, 2 row headers
    hdr_drag: u8,
    /// scrollbar being dragged: 0=none, 1=vertical, 2=horizontal
    sb_drag: u8,
    /// pointer offset inside the thumb when the drag started
    sb_grab: f32,
    /// free-text input for the font face/size/num-fmt combos
    font_buf: String,
    size_buf: String,
    fmt_buf: String,
    /// last laid-out grid rect (screen space), for scroll-to-selection
    area: egui::Rect,
    /// selection as of the previous frame; keep-visible only applies on change
    last_sel: CellRef,
    /// a load/recalc job is running on a worker thread
    busy: bool,
    /// receives the sheet back when the worker finishes
    job_rx: Option<std::sync::mpsc::Receiver<JobDone>>,
    /// abort flag the running worker's loops poll; the "Working…"
    /// overlay's Cancel button sets it
    job_cancel: Option<Arc<AtomicBool>>,
    /// when the current job started — the overlay only shows once a
    /// job outlives a short delay so quick commits don't flash it
    job_started: Option<Instant>,
    /// a >1M-cell mutation waiting for the user's used-range-only /
    /// continue / cancel answer
    pending_big: Option<BigOp>,
    /// files picked while a job was running — opened one at a time
    /// once each job lands so rapid opens queue instead of dropping
    pending_opens: VecDeque<PathBuf>,
    /// workbook tabs — every sheet including the active one; the
    /// active slot holds the name only, its data lives on self.sheet/
    /// self.undo/self.col_widths and swaps in on switch_tab
    tabs: Vec<SheetTab>,
    /// index into `tabs` of the visible sheet
    active_tab: usize,
    /// open documents — the active slot is a placeholder; its live
    /// state sits on this struct's flat fields and swaps in/out via
    /// park_doc/unpark_doc
    docs: Vec<DocTab>,
    /// index into `docs` of the shown document
    active_doc: usize,
    /// the active doc's "Untitled N" number (0 when it came from a
    /// file); parked in DocTab, drawn in the doc tab strip
    untitled: usize,
    /// never-decreasing counter feeding `untitled` — titles stay unique
    /// for the session even after Untitled docs are closed
    untitled_count: usize,
    /// title text as last pushed to the viewport — avoids resending
    /// the same command every frame
    last_title: String,
    /// tab being renamed inline (index into `tabs`) + its edit buffer
    rename_idx: Option<usize>,
    rename_buf: String,
    /// unsaved changes since last save/load
    dirty: bool,
    /// an action waiting for the user's save/discard/cancel answer
    confirm: Option<Confirm>,
    /// a pending merge waiting for the "N cells' content will be
    /// hidden" confirmation — (c0, c1, r0, r1, hidden_count)
    merge_confirm: Option<(u32, u32, u32, u32, usize)>,
    /// help/about modal is open
    show_help: bool,
    /// last copy/cut payload — paste shifts formula refs when it
    /// recognizes its own TSV, and a cut range is cleared after pasting
    clip: Option<Clip>,
    /// autofill drag in progress: (anchor cell, cell under the pointer)
    fill_drag: Option<(CellRef, CellRef)>,
    /// format-toolbar color picker values
    pick_text: [u8; 3],
    pick_fill: [u8; 3],
    /// most-recently-used colors per target, newest first — quick picks
    recent_text: std::collections::VecDeque<[u8; 3]>,
    recent_fill: std::collections::VecDeque<[u8; 3]>,
    /// registered font faces (e.g. "Arial", "Arial Italic") loaded at
    /// startup from the OS font directory
    font_faces: std::collections::HashSet<String>,
    /// the app's default cell face ("Calibri" or "Segoe UI") when one
    /// loaded — None falls back to egui's bundled proportional font
    default_face: Option<String>,
    /// pending result of the background system-font scan
    font_rx: Option<std::sync::mpsc::Receiver<FontScan>>,
    /// Excel-style stats of the current selection, drawn right-aligned
    /// in the status bar; only refreshed when `stats_key` changes
    stats: SelStats,
    /// (anchor, focus, sheet_rev) the cached `stats` were computed for
    /// — None until the first refresh_stats call
    stats_key: Option<(CellRef, CellRef, u64)>,
    /// bumped wherever `self.sheet` is replaced or re-evaluated so the
    /// stats cache notices value changes the selection key can't
    sheet_rev: u64,
    find_open: bool,
    find_text: String,
    replace_text: String,
    find_focus: bool,
    find_hits: Vec<CellRef>,
    find_dirty: bool,
    find_advance: bool,
    reveal_selection: bool,
    sort_dialog: Option<SortDialog>,
}

/// What the last copy/cut put on the clipboard, so a paste back into
/// the app shifts formula refs by the block offset like Excel does.
/// A paste counts as internal only when the text matches byte-for-byte.
/// `styles` mirrors the copied range cell-for-cell so an internal paste
/// restores formatting too (external TSV pastes arrive without it).
#[derive(Clone)]
struct Clip {
    range: (u32, u32, u32, u32),
    text: String,
    styles: Vec<Vec<Option<Style>>>,
    cut: bool,
}

/// What to do after the user answers the unsaved-changes dialog.
enum Confirm {
    /// the window close button with unsaved work somewhere
    Exit,
    /// doc tab [x] on a dirty document (index into `docs`)
    CloseDoc(usize),
}

/// A range mutation deferred by the huge-selection modal. Replaying it
/// after "Used range only" shrinks the selection first, so the op body
/// never needs to know it was guarded.
enum BigOp {
    /// boxed restyle closure (bold/color/font/…)
    Style(Box<dyn Fn(&mut Style) + Send>),
    /// a toolbar border op needs the range too, so it isn't a Style fn
    Border(BorderOp),
    Decimals(bool),
    ClearFmt,
    Delete,
    /// autofill anchor + release cell
    Fill(CellRef, CellRef),
    /// TSV paste payload at the current anchor cell
    Paste(String),
    /// reopen the sort dialog once the selection is settled
    Sort,
}

/// Selection shape for style ops. Whole-column and whole-row picks
/// (header click/drag) write ONE style record per line — Excel's
/// `<col style>`/`customFormat` semantics — so a full-sheet restyle
/// stays O(#lines) and skips the >1M-cell modal entirely. Anything
/// else goes through the per-cell path (which keeps the gate).
enum LineSel {
    Cells,
    /// whole columns lo..=hi selected
    Cols(u32, u32),
    /// whole rows lo..=hi selected
    Rows(u32, u32),
}

/// Result handed back from a worker thread.
struct JobDone {
    /// None when the worker panicked — the UI keeps its own sheet
    sheet: Option<Sheet>,
    undo: Option<UndoStack>,
    status: String,
    /// set only by the open job, replaces the current file path
    file_path: Option<PathBuf>,
    /// new dirty state; None keeps the current one
    dirty: Option<bool>,
    /// (column, widest display text) found by an autofit job;
    /// the UI measures its exact rendered width
    col_w: Option<(usize, String)>,
    /// column widths imported by the open job (xlsx `<col>` elements)
    widths: Option<Vec<f32>>,
    /// whole workbook (name, sheet, widths) from a load job — takes
    /// precedence over the single-sheet fields
    book: Option<Vec<(String, Sheet, Vec<f32>)>>,
}

impl JobDone {
    /// Aborted on the cancel flag — sheet/undo stay `None` so the UI
    /// keeps its pre-job state instead of a half-applied clone.
    fn cancelled() -> Self {
        Self {
            sheet: None,
            undo: None,
            status: "Cancelled".into(),
            file_path: None,
            dirty: None,
            col_w: None,
            widths: None,
            book: None,
        }
    }
}

impl Default for SheetApp {
    fn default() -> Self {
        Self {
            sheet: Sheet::new(),
            undo: UndoStack::new(),
            selected: CellRef { col: 0, row: 0 },
            sel_anchor: CellRef { col: 0, row: 0 },
            sel_drag: false,
            suppress_click: false,
            editing: false,
            edit_buf: String::new(),
            bar_buf: String::new(),
            bar_focus: false,
            file_path: None,
            status: "Ready".into(),
            col_widths: vec![COL_W; VISIBLE_COLS as usize],
            scroll: egui::Vec2::ZERO,
            resize_col: None,
            resize_row: None,
            grid_menu: None,
            hdr_drag: 0,
            sb_drag: 0,
            sb_grab: 0.0,
            font_buf: String::new(),
            size_buf: String::new(),
            fmt_buf: String::new(),
            area: egui::Rect::ZERO,
            last_sel: CellRef { col: 0, row: 0 },
            busy: false,
            job_rx: None,
            job_cancel: None,
            job_started: None,
            pending_big: None,
            pending_opens: VecDeque::new(),
            tabs: vec![SheetTab::new("Sheet1")],
            active_tab: 0,
            docs: vec![DocTab::default()],
            active_doc: 0,
            untitled: 1,
            untitled_count: 1,
            last_title: String::new(),
            rename_idx: None,
            rename_buf: String::new(),
            dirty: false,
            confirm: None,
            merge_confirm: None,
            show_help: false,
            clip: None,
            fill_drag: None,
            pick_text: [0, 0, 0],
            pick_fill: [255, 255, 255],
            recent_text: std::collections::VecDeque::new(),
            recent_fill: std::collections::VecDeque::new(),
            font_faces: std::collections::HashSet::new(),
            default_face: None,
            font_rx: None,
            stats: SelStats::default(),
            stats_key: None,
            sheet_rev: 0,
            find_open: false,
            find_text: String::new(),
            replace_text: String::new(),
            find_focus: false,
            find_hits: Vec::new(),
            find_dirty: true,
            find_advance: false,
            reveal_selection: false,
            sort_dialog: None,
        }
    }
}

/// Load the `FONTS` table faces from the OS font directory and register
/// them with egui. Each file becomes a `FontFamily::Name` — variants are
/// separate families ("Arial Italic") since egui has no style axis.
/// Faces that can't be read are skipped; egui's default fonts stay as
/// the fallback tail of every registered family.
fn load_system_fonts(ctx: &egui::Context) -> (std::collections::HashSet<String>, Option<String>) {
    let mut registered = std::collections::HashSet::new();
    let mut defs = egui::FontDefinitions::default();
    let dirs = [
        std::env::var("WINDIR")
            .map(|w| format!("{w}\\Fonts"))
            .unwrap_or_else(|_| "C:\\Windows\\Fonts".into()),
        "/usr/share/fonts".into(),
        "/System/Library/Fonts".into(),
    ];
    let fallback: Vec<String> = defs
        .families
        .get(&egui::FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();
    for &(family, regular, italic, bold, bi) in rustsheet::model::FONTS {
        for (variant, file) in [
            (family, regular),
            ("Italic", italic),
            ("Bold", bold),
            ("Bold Italic", bi),
        ] {
            let name = if variant == family {
                family.to_string()
            } else {
                format!("{family} {variant}")
            };
            let mut loaded = false;
            for d in &dirs {
                if let Ok(bytes) = std::fs::read(std::path::Path::new(d).join(file)) {
                    defs.font_data
                        .insert(name.clone(), egui::FontData::from_owned(bytes).into());
                    let mut chain = vec![name.clone()];
                    chain.extend(fallback.iter().cloned());
                    defs.families
                        .insert(egui::FontFamily::Name(name.clone().into()), chain);
                    registered.insert(name);
                    loaded = true;
                    break;
                }
            }
            if !loaded {
                break; // no regular face -> skip the family's variants
            }
        }
    }
    // Make the first available spreadsheet face the app's default
    // proportional font — egui's bundled fallback reads badly for
    // spreadsheet data. Calibri is Excel's default, Segoe UI ships
    // with every Windows; either beats the bundled font.
    let mut default_face = None;
    for face in ["Calibri", "Segoe UI"] {
        if registered.contains(face) {
            defs.families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, face.into());
            default_face = Some(face.to_string());
            break;
        }
    }
    // toolbar icons — phosphor slots behind the primary face so its
    // private-use glyphs resolve wherever they appear
    egui_phosphor::add_to_fonts(&mut defs, egui_phosphor::Variant::Regular);
    ctx.set_fonts(defs);
    (registered, default_face)
}

/// Faces discovered by the background font scan.
struct FontScan {
    faces: std::collections::HashSet<String>,
}

/// First name-table entry for `id`, preferring a unicode record.
fn font_name_of(face: &ttf_parser::Face, id: u16) -> Option<String> {
    face.names()
        .into_iter()
        .find(|n| n.name_id == id && n.is_unicode())
        .or_else(|| face.names().into_iter().find(|n| n.name_id == id))
        .and_then(|n| n.to_string())
}

/// Scan the OS font directories on a worker thread: every .ttf/.otf
/// face (all faces of .ttc collections) becomes an egui family named
/// "{Family}" or "{Family} {Subfamily}" — same convention the curated
/// loader uses, so "Calibri Bold" resolves for `cell_font`. Families
/// are appended to the `model` font registry for `Style::font`. One
/// `set_fonts` at the end keeps atlas rebuilds to a single repaint.
fn spawn_font_scan(ctx: egui::Context) -> std::sync::mpsc::Receiver<FontScan> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let dirs = [
            std::env::var("WINDIR")
                .map(|w| format!("{w}\\Fonts"))
                .unwrap_or_else(|_| "C:\\Windows\\Fonts".into()),
            "/usr/share/fonts".into(),
            "/System/Library/Fonts".into(),
        ];
        let mut defs = egui::FontDefinitions::default();
        // append egui's bundled fonts as per-family fallbacks so sparse
        // faces (dingbats, symbol fonts) still render missing glyphs
        let fallback: Vec<String> = defs
            .families
            .get(&egui::FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        let mut faces = std::collections::HashSet::new();
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_ascii_lowercase());
                if !matches!(ext.as_deref(), Some("ttf" | "otf" | "ttc" | "otc")) {
                    continue;
                }
                let Ok(bytes) = std::fs::read(&path) else {
                    continue;
                };
                for index in 0..ttf_parser::fonts_in_collection(&bytes).unwrap_or(1) {
                    let Ok(face) = ttf_parser::Face::parse(&bytes, index) else {
                        continue;
                    };
                    let Some(family) =
                        font_name_of(&face, ttf_parser::name_id::FAMILY).filter(|f| !f.is_empty())
                    else {
                        continue;
                    };
                    let sub =
                        font_name_of(&face, ttf_parser::name_id::SUBFAMILY).unwrap_or_default();
                    let face_name = match sub.as_str() {
                        "" | "Regular" | "Normal" | "Plain" | "Book" => family.clone(),
                        s => format!("{family} {s}"),
                    };
                    if !faces.insert(face_name.clone()) {
                        continue;
                    }
                    let data = egui::FontData {
                        index,
                        ..egui::FontData::from_owned(bytes.clone())
                    };
                    defs.font_data
                        .insert(face_name.clone(), std::sync::Arc::new(data));
                    let mut list = vec![face_name.clone()];
                    list.extend(fallback.iter().cloned());
                    defs.families
                        .insert(egui::FontFamily::Name(face_name.into()), list);
                    rustsheet::model::register_font_family(&family);
                }
            }
        }
        // same default-face rule the sync loader applied
        for face in ["Calibri", "Segoe UI"] {
            if faces.contains(face) {
                defs.families
                    .entry(egui::FontFamily::Proportional)
                    .or_default()
                    .insert(0, face.into());
                break;
            }
        }
        if faces.contains("Consolas") {
            defs.families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .insert(0, "Consolas".into());
        }
        // keep the icon font across this rebuild — set_fonts replaces
        // all definitions wholesale
        egui_phosphor::add_to_fonts(&mut defs, egui_phosphor::Variant::Regular);
        ctx.set_fonts(defs);
        ctx.request_repaint();
        let _ = tx.send(FontScan { faces });
    });
    rx
}

/// Raw text for a cell filled `dcol`/`drow` steps away from the source.
/// Formulas get refs shifted; numbers/dates increment by the step count;
/// everything else repeats verbatim.
fn fill_raw(src_raw: &str, dcol: i64, drow: i64) -> String {
    use rustsheet::engine::literal_value;
    use rustsheet::formula::parse_formula;
    if let Some(body) = src_raw.strip_prefix('=') {
        match parse_formula(body) {
            Ok(e) => {
                let s = e.shifted(dcol, drow);
                if s.has_shift_error() {
                    "#REF!".into()
                } else {
                    format!("={}", s.to_source())
                }
            }
            // unparseable formula — repeat as-is rather than lose content
            Err(_) => src_raw.to_string(),
        }
    } else {
        match literal_value(src_raw) {
            Value::Number(n) => {
                let step = if drow != 0 { drow } else { dcol };
                Value::Number(n + step as f64).display()
            }
            Value::Date(d) => {
                let step = if drow != 0 { drow } else { dcol };
                Value::Date(d + step).display()
            }
            _ => src_raw.to_string(),
        }
    }
}

/// Paste-transform for an in-app copy: shift formula refs by the block
/// offset; literals paste verbatim (no autofill-style increment).
fn shift_raw(src_raw: &str, dcol: i64, drow: i64) -> String {
    use rustsheet::formula::parse_formula;
    if let Some(body) = src_raw.strip_prefix('=') {
        match parse_formula(body) {
            Ok(e) => {
                let s = e.shifted(dcol, drow);
                if s.has_shift_error() {
                    "#REF!".into()
                } else {
                    format!("={}", s.to_source())
                }
            }
            Err(_) => src_raw.to_string(),
        }
    } else {
        src_raw.to_string()
    }
}

/// F4 in a formula editor: cycle the ref under the cursor through
/// A1 → $A$1 → A$1 → $A1 → A1 (Excel's order). Returns the new
/// cursor char index when a ref was rewritten.
fn cycle_ref_anchor(buf: &mut String, pos: usize) -> Option<usize> {
    if !buf.starts_with('=') {
        return None;
    }
    let b = buf.as_bytes();
    let mut i = 1usize; // skip '='
    while i < b.len() {
        if b[i] == b'"' {
            i += 1;
            while i < b.len() && b[i] != b'"' {
                i += 1;
            }
            i += 1;
            continue;
        }
        let start = i;
        let mut j = i;
        let (mut acol, mut arow) = (false, false);
        if j < b.len() && b[j] == b'$' {
            acol = true;
            j += 1;
        }
        let letters = j;
        while j < b.len() && b[j].is_ascii_alphabetic() {
            j += 1;
        }
        if j == letters {
            i = start + 1;
            continue;
        }
        if j < b.len() && b[j] == b'$' {
            arow = true;
            j += 1;
        }
        let digits = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j == digits {
            // bare identifier (function name, etc.) — skip it
            i = j.max(start + 1);
            continue;
        }
        let (start, end) = (start, j);
        if pos > start && pos <= end {
            let (nac, nar) = match (acol, arow) {
                (false, false) => (true, true),
                (true, true) => (false, true),
                (false, true) => (true, false),
                (true, false) => (false, false),
            };
            let core: String = buf[start..end]
                .chars()
                .filter(|&c| c.is_ascii_alphanumeric())
                .collect();
            let new = format!(
                "{}{}{}{}",
                if nac { "$" } else { "" },
                &core[..core.len()
                    - core
                        .chars()
                        .rev()
                        .take_while(|c| c.is_ascii_digit())
                        .count()],
                if nar { "$" } else { "" },
                &core[core.len()
                    - core
                        .chars()
                        .rev()
                        .take_while(|c| c.is_ascii_digit())
                        .count()..],
            );
            buf.replace_range(start..end, &new);
            return Some(start + new.len());
        }
        i = end;
    }
    None
}

/// Apply F4 to a single-line TextEdit: rewrite the buffer and put the
/// caret at the end of the cycled ref.
fn f4_cycle(buf: &mut String, id: egui::Id, ctx: &egui::Context) {
    let mut st = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
    let pos = st
        .cursor
        .char_range()
        .map(|r| r.primary.index)
        .unwrap_or(usize::MAX);
    if let Some(cur) = cycle_ref_anchor(buf, pos) {
        let c = egui::text::CCursor::new(cur);
        st.cursor.set_char_range(Some(egui::text::CCursorRange {
            primary: c,
            secondary: c,
        }));
        st.store(ctx, id);
    }
}

/// Load `.xlsx` via xlsx_io, everything else via csv_io.
/// Returns (name, sheet, col-widths-px) tuples in workbook order;
/// csv wraps a single unnamed sheet.
fn load_any(path: &std::path::Path) -> Result<Vec<(String, Sheet, Vec<f32>)>, String> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("xlsx"))
    {
        rustsheet::xlsx_io::load_file(path)
    } else {
        csv_io::load_file(path).map(|s| vec![("Sheet1".into(), s, Vec::new())])
    }
}

/// One workbook tab. The ACTIVE tab's live state sits directly on
/// `self.sheet`/`self.undo`/`self.col_widths`; parked tabs keep theirs
/// here and swap in on `switch_tab`.
struct SheetTab {
    name: String,
    sheet: Sheet,
    undo: UndoStack,
    col_widths: Vec<f32>,
    sel: CellRef,
    scroll: egui::Vec2,
}

impl SheetTab {
    fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            sheet: Sheet::new(),
            undo: UndoStack::new(),
            col_widths: vec![COL_W; VISIBLE_COLS as usize],
            sel: CellRef { col: 0, row: 0 },
            scroll: egui::Vec2::ZERO,
        }
    }
}

impl Default for SheetTab {
    fn default() -> Self {
        Self::new("")
    }
}

/// One open document. The ACTIVE doc's live state sits directly on
/// SheetApp's flat fields; parked docs keep theirs here and swap in on
/// `switch_doc` — the same pattern SheetTab uses for sheets, so no
/// `self.doc()` rename is needed anywhere.
struct DocTab {
    sheet: Sheet,
    undo: UndoStack,
    col_widths: Vec<f32>,
    /// this doc's sheet tabs (active slot is a placeholder, like the
    /// doc itself)
    tabs: Vec<SheetTab>,
    active_tab: usize,
    sel: CellRef,
    sel_anchor: CellRef,
    scroll: egui::Vec2,
    last_sel: CellRef,
    file_path: Option<PathBuf>,
    dirty: bool,
    bar_buf: String,
    find_hits: Vec<CellRef>,
    find_dirty: bool,
    /// 1-based number for the "Untitled N" label when there's no file
    untitled: usize,
    /// the doc's own stats-cache revision (4c): parked per doc so the
    /// (anchor, focus, rev) key can't alias across documents
    sheet_rev: u64,
}

impl Default for DocTab {
    fn default() -> Self {
        Self {
            sheet: Sheet::new(),
            undo: UndoStack::new(),
            col_widths: vec![COL_W; VISIBLE_COLS as usize],
            tabs: vec![SheetTab::new("Sheet1")],
            active_tab: 0,
            sel: CellRef { col: 0, row: 0 },
            sel_anchor: CellRef { col: 0, row: 0 },
            scroll: egui::Vec2::ZERO,
            last_sel: CellRef { col: 0, row: 0 },
            file_path: None,
            dirty: false,
            bar_buf: String::new(),
            find_hits: Vec::new(),
            find_dirty: true,
            untitled: 0,
            sheet_rev: 0,
        }
    }
}

/// Rewrite `from!…` refs inside every formula of `sheet` — `to` Some
/// is a rename, None means the sheet was deleted (→ `#REF!`).
fn retarget_formulas(sheet: &mut Sheet, from: &str, to: Option<&str>) {
    let mut changes = Vec::new();
    for (r, c) in sheet.iter_cells() {
        if let Some(src) = c.raw.strip_prefix('=') {
            if let Ok(e) = parse_formula(src) {
                let e2 = e.retarget_sheet(from, to);
                if e2 != e {
                    changes.push((*r, format!("={}", e2.to_source())));
                }
            }
        }
    }
    for (r, raw) in changes {
        // set_raw keeps the cell's style; retargeted cells are few
        sheet.set_raw(&r, &raw);
    }
}

/// Collect `(sheet, lo, hi)` cell/range spans referenced by an AST —
/// `sheet` is `None` for unqualified (same-sheet) refs. Drives the
/// Excel-style colored boxes while a formula is being edited.
fn ref_spans(e: &rustsheet::formula::Expr, out: &mut Vec<(Option<String>, CellRef, CellRef)>) {
    use rustsheet::formula::Expr as E;
    let norm = |a: &rustsheet::formula::Ref, b: &rustsheet::formula::Ref| {
        (
            CellRef {
                col: a.cell.col.min(b.cell.col),
                row: a.cell.row.min(b.cell.row),
            },
            CellRef {
                col: a.cell.col.max(b.cell.col),
                row: a.cell.row.max(b.cell.row),
            },
        )
    };
    match e {
        E::Cell(r) => out.push((None, r.cell, r.cell)),
        E::SheetCell(s, r) => out.push((Some(s.clone()), r.cell, r.cell)),
        E::Range(a, b) => {
            let (lo, hi) = norm(a, b);
            out.push((None, lo, hi));
        }
        E::SheetRange(s, a, b) => {
            let (lo, hi) = norm(a, b);
            out.push((Some(s.clone()), lo, hi));
        }
        E::Neg(x) => ref_spans(x, out),
        E::Add(a, b)
        | E::Concat(a, b)
        | E::Sub(a, b)
        | E::Mul(a, b)
        | E::Div(a, b)
        | E::Cmp(_, a, b) => {
            ref_spans(a, out);
            ref_spans(b, out);
        }
        E::Func(_, args) => {
            for a in args {
                ref_spans(a, out);
            }
        }
        _ => {}
    }
}

/// Column widths from a file get padded to the full table size — the
/// grid indexes `col_widths[c]` unconditionally.
fn pad_widths(mut w: Vec<f32>) -> Vec<f32> {
    w.resize(VISIBLE_COLS as usize, COL_W);
    w
}

/// The Borders dropdown's choices — the Excel subset. Outside ops are
/// position-dependent, so the worker computes each cell's edge set.
#[derive(Clone, Copy, PartialEq, Debug)]
enum BorderOp {
    /// all four sides of every cell
    All,
    /// perimeter edges only, thin
    Outside,
    /// perimeter edges only, thick (Excel's "Thick Box Border")
    ThickOutside,
    /// bottom edge of every cell
    Bottom,
    /// remove borders only (other style fields untouched)
    Clear,
}

/// The edge the menu ops write — no color picker for borders yet.
fn border_edge(w: BorderWeight) -> BorderEdge {
    BorderEdge {
        weight: w,
        color: None,
    }
}

/// Increase/decrease-decimal on a number format, keeping the format
/// family. `shown` = decimals a General-format cell currently displays
/// (line records pass 0 — there's no value to measure).
fn decimals_nf(
    nf: Option<rustsheet::model::NumFmt>,
    shown: u8,
    more: bool,
) -> rustsheet::model::NumFmt {
    use rustsheet::model::NumFmt;
    let step = |d: u8| {
        if more {
            d.saturating_add(1).min(9)
        } else {
            d.saturating_sub(1)
        }
    };
    match nf {
        None => NumFmt::Fixed(step(shown)),
        Some(NumFmt::Fixed(d)) => NumFmt::Fixed(step(d)),
        Some(NumFmt::Grouped(d)) => NumFmt::Grouped(step(d)),
        Some(NumFmt::Currency(d, c)) => NumFmt::Currency(step(d), c),
        Some(NumFmt::Percent(d)) => NumFmt::Percent(step(d)),
        Some(NumFmt::Date) => NumFmt::Fixed(step(0)),
    }
}

/// Merge the op into a cell's existing borders: side ops overwrite
/// only their own sides (Excel semantics — "Bottom border" keeps an
/// existing outline), `All`/`Clear` replace the whole set.
fn apply_border(st: &mut Style, col: u32, row: u32, range: (u32, u32, u32, u32), op: BorderOp) {
    let (c0, c1, r0, r1) = range;
    match op {
        BorderOp::All => st.borders = Some(BorderSet::all(border_edge(BorderWeight::Thin))),
        BorderOp::Clear => st.borders = None,
        BorderOp::Outside | BorderOp::ThickOutside => {
            let w = if op == BorderOp::Outside {
                BorderWeight::Thin
            } else {
                BorderWeight::Thick
            };
            let mut b = st.borders.unwrap_or_default();
            let m = BorderSet::outside(col, row, c0, c1, r0, r1, border_edge(w));
            b.left = m.left.or(b.left);
            b.right = m.right.or(b.right);
            b.top = m.top.or(b.top);
            b.bottom = m.bottom.or(b.bottom);
            st.borders = b.or_none();
        }
        BorderOp::Bottom => {
            let mut b = st.borders.unwrap_or_default();
            b.bottom = Some(border_edge(BorderWeight::Thin));
            st.borders = b.or_none();
        }
    }
}

// `.0±` stepper — Excel's increase/decrease decimal buttons.
fn decimal_button(ui: &mut egui::Ui, more: bool) -> egui::Response {
    let resp = ui.add_sized([26.0, 26.0], egui::Button::new(""));
    let c = resp.rect.center();
    let p = ui.painter();
    let col = ui.visuals().text_color();
    p.text(
        c + egui::vec2(-1.0, 1.0),
        egui::Align2::CENTER_CENTER,
        ".0",
        egui::FontId::proportional(10.0),
        col,
    );
    p.text(
        c + egui::vec2(5.0, -5.0),
        egui::Align2::CENTER_CENTER,
        if more { "+" } else { "\u{2212}" },
        egui::FontId::proportional(8.0),
        col,
    );
    resp
}

/// Toolbar button that paints a 3-line paragraph glyph for an alignment.
fn align_button(
    ui: &mut egui::Ui,
    align: rustsheet::model::HAlign,
    active: bool,
) -> egui::Response {
    use rustsheet::model::HAlign;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
    if active {
        ui.painter()
            .rect_filled(rect, 4.0, ui.visuals().widgets.active.bg_fill);
    }
    ui.painter().rect_stroke(
        rect,
        4.0,
        if resp.hovered() {
            ui.visuals().widgets.hovered.bg_stroke
        } else {
            // noninteractive bg_stroke is the panel-border color —
            // inactive.bg_stroke is too faint to read as a button edge
            ui.visuals().widgets.noninteractive.bg_stroke
        },
        egui::StrokeKind::Inside,
    );
    let col = ui.visuals().text_color();
    let stroke = egui::Stroke::new(1.6, col);
    let w = rect.width() - 10.0;
    for (i, frac) in [1.0, 0.7, 1.0].iter().enumerate() {
        let y = rect.top() + 6.0 + i as f32 * 5.0;
        let len = w * frac;
        let x = match align {
            HAlign::Left => rect.left() + 5.0,
            HAlign::Right => rect.right() - 5.0 - len,
            HAlign::Center => rect.center().x - len / 2.0,
        };
        ui.painter()
            .line_segment([egui::pos2(x, y), egui::pos2(x + len, y)], stroke);
    }
    resp
}

/// Merge & Center toggle: a 2x2 cell box (faint separators) with two
/// arrows collapsing inward — `active` highlights like the align
/// buttons when the selection is exactly one merge.
fn merge_button(ui: &mut egui::Ui, active: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
    if active {
        ui.painter()
            .rect_filled(rect, 4.0, ui.visuals().widgets.active.bg_fill);
    }
    ui.painter().rect_stroke(
        rect,
        4.0,
        if resp.hovered() {
            ui.visuals().widgets.hovered.bg_stroke
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke
        },
        egui::StrokeKind::Inside,
    );
    let inner = rect.shrink(5.0);
    let faint = egui::Stroke::new(0.8, ui.visuals().text_color().linear_multiply(0.4));
    ui.painter()
        .rect_stroke(inner, 0.0, faint, egui::StrokeKind::Inside);
    ui.painter().vline(inner.center().x, inner.y_range(), faint);
    ui.painter().hline(inner.x_range(), inner.center().y, faint);
    // two small arrowheads pointing into the box middle
    let stroke = egui::Stroke::new(1.4, ui.visuals().text_color());
    let c = inner.center();
    for dir in [-1.0_f32, 1.0] {
        let tip = egui::pos2(c.x + dir * 2.0, c.y);
        ui.painter()
            .line_segment([egui::pos2(c.x + dir * 6.0, c.y), tip], stroke);
        ui.painter()
            .line_segment([tip, egui::pos2(tip.x + dir * 2.4, tip.y - 2.0)], stroke);
        ui.painter()
            .line_segment([tip, egui::pos2(tip.x + dir * 2.4, tip.y + 2.0)], stroke);
    }
    resp
}

/// Swatch button that opens a popup holding the full color picker plus
/// the recent-colors strip. The picker edits the swatch live; the chosen
/// color is only returned once — when the popup closes.
fn color_picker_button(
    ui: &mut egui::Ui,
    id: &str,
    rgb: &mut [u8; 3],
    recent: &std::collections::VecDeque<[u8; 3]>,
    tip: &str,
    auto_label: &str,
) -> Option<Option<[u8; 3]>> {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
    ui.painter()
        .rect_filled(rect, 3.0, egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
    ui.painter().rect_stroke(
        rect,
        3.0,
        egui::Stroke::new(1.0, egui::Color32::from_gray(140)),
        egui::StrokeKind::Inside,
    );
    let resp = resp.on_hover_text(tip);
    let popup_id = ui.id().with(id);
    // track open-state across frames ourselves: is_popup_open can already
    // be cleared when egui handles the outside-click before we run
    let state_id = popup_id.with("open");
    let auto_id = popup_id.with("auto");
    let was_open = ui
        .ctx()
        .data_mut(|d| d.get_temp::<bool>(state_id))
        .unwrap_or(false);
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }
    let _popup = egui::popup::popup_below_widget(
        ui,
        popup_id,
        &resp,
        egui::popup::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            // our picker: SV square is slider_width^2, RGB row is just
            // the three fields — no U8/copy buttons taking space
            ui.spacing_mut().slider_width = 165.0;
            sheet_color_picker(ui, popup_id, rgb);
            ui.add_space(6.0);
            // Excel-style palette below the picker: ~165px wide
            // (10 swatches * 12px + 9 gaps * 5px)
            ui.spacing_mut().item_spacing = egui::vec2(5.0, 0.0);
            let pick = |ui: &mut egui::Ui, tip: &str, c: [u8; 3], rgb: &mut [u8; 3]| {
                if palette_swatch(ui, tip, c) {
                    *rgb = c;
                    ui.ctx().memory_mut(|m| m.close_popup());
                }
            };
            let row =
                |ui: &mut egui::Ui,
                 cs: &[NamedColor],
                 rgb: &mut [u8; 3],
                 pick: &dyn Fn(&mut egui::Ui, &str, [u8; 3], &mut [u8; 3])| {
                    ui.horizontal(|ui| {
                        for &(tip, c) in cs {
                            pick(ui, tip, c, rgb);
                        }
                    });
                };
            // "Automatic"/"No fill" row: white swatch with a red strike —
            // clears the color instead of picking one
            ui.horizontal(|ui| {
                let auto_pick = |ui: &mut egui::Ui| {
                    ui.ctx().data_mut(|d| d.insert_temp(auto_id, true));
                    ui.ctx().memory_mut(|m| m.close_popup());
                };
                let (rc, rr) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::click());
                ui.painter().rect_filled(rc, 1.0, egui::Color32::WHITE);
                ui.painter().rect_stroke(
                    rc,
                    1.0,
                    ui.visuals().widgets.inactive.bg_stroke,
                    egui::StrokeKind::Inside,
                );
                ui.painter().line_segment(
                    [
                        rc.left_top() + egui::vec2(1.0, 1.0),
                        rc.right_bottom() - egui::vec2(1.0, 1.0),
                    ],
                    egui::Stroke::new(1.0, egui::Color32::RED),
                );
                if rr.on_hover_text(auto_label).clicked() {
                    auto_pick(ui);
                }
                if ui
                    .add(egui::Label::new(auto_label).sense(egui::Sense::click()))
                    .clicked()
                {
                    auto_pick(ui);
                }
            });
            // theme grid, one row across all 10 columns
            for r in 0..THEME_GRID[0].len() {
                ui.horizontal(|ui| {
                    for col in THEME_GRID {
                        let (tip, c) = col[r];
                        pick(ui, tip, c, rgb);
                    }
                });
            }
            row(ui, STANDARD_ROW, rgb, &pick);
            if !recent.is_empty() {
                ui.add_space(4.0);
                // shaded background marks the MRU strip as
                // "your picks" vs the fixed standard palette
                egui::Frame::default()
                    .fill(egui::Color32::from_gray(232))
                    .corner_radius(2.0)
                    .inner_margin(egui::Margin::same(2))
                    .show(ui, |ui| {
                        let mru: Vec<NamedColor> =
                            recent.iter().map(|&c| ("Recent color", c)).collect();
                        row(ui, &mru, rgb, &pick);
                    });
            }
        },
    );
    let now_open = ui.memory(|m| m.is_popup_open(popup_id));
    ui.ctx().data_mut(|d| d.insert_temp(state_id, now_open));
    // popup was open and just closed -> commit the final color
    if was_open && !now_open {
        let auto = ui
            .ctx()
            .data_mut(|d| d.get_temp::<bool>(auto_id))
            .unwrap_or(false);
        ui.ctx().data_mut(|d| d.insert_temp(auto_id, false));
        if auto {
            Some(None) // "Automatic"/"No fill": clear the color
        } else {
            Some(Some(*rgb))
        }
    } else {
        None
    }
}

/// Clear-format toolbar glyph: a small cell outline with a diagonal strike.
fn clear_format_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
    ui.painter().rect_stroke(
        rect,
        4.0,
        if resp.hovered() {
            ui.visuals().widgets.hovered.bg_stroke
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke
        },
        egui::StrokeKind::Inside,
    );
    let col = ui.visuals().text_color();
    let stroke = egui::Stroke::new(1.5, col);
    let inner = rect.shrink(6.0);
    ui.painter()
        .rect_stroke(inner, 1.0, stroke, egui::StrokeKind::Inside);
    ui.painter()
        .line_segment([inner.left_bottom(), inner.right_top()], stroke);
    resp
}

/// Borders dropdown: a 3×3 grid glyph plus chevron, opening a popup
/// with the Excel-subset ops. Returns the picked op (clicks inside the
/// popup close it, like egui's own menus).
fn borders_button(ui: &mut egui::Ui) -> Option<BorderOp> {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(28.0, 22.0), egui::Sense::click());
    ui.painter().rect_stroke(
        rect,
        4.0,
        if resp.hovered() {
            ui.visuals().widgets.hovered.bg_stroke
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke
        },
        egui::StrokeKind::Inside,
    );
    let col = ui.visuals().text_color();
    let stroke = egui::Stroke::new(1.0, col);
    // grid glyph on the left half, chevron on the right
    let g = egui::Rect::from_min_size(
        rect.left_top() + egui::vec2(5.0, 6.0),
        egui::vec2(12.0, 10.0),
    );
    ui.painter()
        .rect_stroke(g, 0.0, stroke, egui::StrokeKind::Inside);
    for i in 1..3 {
        let x = g.left() + g.width() * i as f32 / 3.0;
        let y = g.top() + g.height() * i as f32 / 3.0;
        ui.painter()
            .line_segment([egui::pos2(x, g.top()), egui::pos2(x, g.bottom())], stroke);
        ui.painter()
            .line_segment([egui::pos2(g.left(), y), egui::pos2(g.right(), y)], stroke);
    }
    let c = egui::pos2(rect.right() - 6.0, rect.center().y);
    ui.painter().line_segment(
        [c + egui::vec2(-2.5, -1.0), c + egui::vec2(0.0, 1.5)],
        stroke,
    );
    ui.painter().line_segment(
        [c + egui::vec2(2.5, -1.0), c + egui::vec2(0.0, 1.5)],
        stroke,
    );
    let resp = resp.on_hover_text("Borders");
    let popup_id = ui.id().with("borders_menu");
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }
    let mut picked = None;
    let _popup = egui::popup::popup_below_widget(
        ui,
        popup_id,
        &resp,
        egui::popup::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(140.0);
            for (op, label) in [
                (BorderOp::All, "All borders"),
                (BorderOp::Outside, "Outside borders"),
                (BorderOp::ThickOutside, "Thick outside border"),
                (BorderOp::Bottom, "Bottom border"),
                (BorderOp::Clear, "No borders"),
            ] {
                if ui.selectable_label(false, label).clicked() {
                    picked = Some(op);
                    ui.ctx().memory_mut(|m| m.close_popup());
                }
            }
        },
    );
    picked
}

/// pt → egui logical px at 96 dpi — Excel's rendering baseline; egui's
/// pixels_per_point still applies on top for OS display scaling.
const PT2PX: f32 = 96.0 / 72.0;
/// workbook default — Excel's standard 11pt cell font
const CELL_PT: f32 = 11.0;
/// egui chrome text (toolbar, dropdowns, buttons, status bar, tabs) —
/// Excel's UI is ~9pt Segoe UI
const UI_SZ: f32 = 12.0;
/// column/row headers draw smaller than the workbook font — Excel shows
/// them visually smaller than cell text
const HEADER_SZ: f32 = UI_SZ;
/// Excel's font-size dropdown entries (pt)
const FONT_SIZES: &[f32] = &[
    8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 26.0, 28.0, 36.0, 48.0, 72.0,
];

/// "11" for whole points, "10.5" for half points.
fn pt_label(pt: f32) -> String {
    if pt == pt.round() {
        format!("{}", pt as i64)
    } else {
        format!("{pt}")
    }
}

impl SheetApp {
    /// Move the sheet + undo stack to a worker thread, run `f` on them and
    /// send the result back through `job_rx`. While a job is in flight the
    /// UI keeps repainting and `busy` blocks new mutations. `f` also gets
    /// the job's cancel flag — long loops poll it and return
    /// `JobDone::cancelled()` on abort.
    fn run_job(
        &mut self,
        ctx: egui::Context,
        status: &str,
        f: impl FnOnce(Sheet, UndoStack, &AtomicBool) -> JobDone + Send + 'static,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status = status.to_string();
        let cancel = Arc::new(AtomicBool::new(false));
        self.job_cancel = Some(cancel.clone());
        self.job_started = Some(Instant::now());
        let (tx, rx) = std::sync::mpsc::channel();
        self.job_rx = Some(rx);
        // clone so the UI keeps showing the current sheet while the job runs
        let sheet = self.sheet.clone();
        let undo = self.undo.clone();
        std::thread::spawn(move || {
            eprintln!("[job] worker started");
            let done =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(sheet, undo, &cancel)))
                    .unwrap_or_else(|e| {
                        let msg = e
                            .downcast_ref::<&str>()
                            .map(|s| (*s).to_string())
                            .or_else(|| e.downcast_ref::<String>().cloned())
                            .unwrap_or_else(|| "panic".into());
                        JobDone {
                            sheet: None,
                            undo: None,
                            status: format!("Job failed: {msg}"),
                            file_path: None,
                            dirty: None,
                            col_w: None,
                            widths: None,
                            book: None,
                        }
                    });
            eprintln!("[job] worker finished, sending result");
            let _ = tx.send(done);
            ctx.request_repaint();
        });
    }

    /// Pick up a finished job's sheet/undo/status if one arrived.
    fn poll_job(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.job_rx {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    // worker thread died — its sender is gone and no
                    // JobDone will ever arrive; unblock instead of spinning forever
                    self.job_rx = None;
                    self.job_cancel = None;
                    self.job_started = None;
                    self.busy = false;
                    self.status = "Job failed".into();
                    self.find_advance = false;
                    return;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Ok(done) => {
                    let succeeded = done.sheet.is_some();
                    if let Some(book) = done.book {
                        // whole-workbook load — rebuild the tab list;
                        // the active slot's live fields move in below
                        self.tabs = book
                            .into_iter()
                            .map(|(name, sheet, w)| SheetTab {
                                name,
                                sheet,
                                undo: UndoStack::new(),
                                col_widths: pad_widths(w),
                                sel: CellRef { col: 0, row: 0 },
                                scroll: egui::Vec2::ZERO,
                            })
                            .collect();
                        if self.tabs.is_empty() {
                            self.tabs.push(SheetTab::new("Sheet1"));
                        }
                        self.active_tab = 0;
                        let mut t = SheetTab::default();
                        std::mem::swap(&mut t, &mut self.tabs[0]);
                        self.tabs[0].name = t.name.clone();
                        self.sheet = t.sheet;
                        self.undo = t.undo;
                        self.col_widths = t.col_widths;
                        self.select(t.sel.col, t.sel.row);
                        self.scroll = t.scroll;
                        self.last_sel = self.selected;
                        // the worker already ran set_extern on this
                        // sheet — only sync_extern's cheap resets are
                        // still needed, not its O(cells) snapshot
                        self.resize_row = None;
                        self.sort_dialog = None;
                        self.find_dirty = true;
                        self.sheet_rev += 1;
                    }
                    if let Some(s) = done.sheet {
                        self.sheet = s;
                        self.sheet_rev += 1;
                    }
                    if let Some(u) = done.undo {
                        self.undo = u;
                    }
                    if done.file_path.is_some() {
                        self.file_path = done.file_path;
                    }
                    self.status = done.status;
                    if let Some(d) = done.dirty {
                        self.dirty = d;
                    }
                    if let Some((c, text)) = done.col_w {
                        // exact rendered width of the widest cell text,
                        // same font/size the painter uses
                        let w = ctx.fonts(|f| {
                            f.layout_no_wrap(text, self.cell_font(None).0, egui::Color32::BLACK)
                                .size()
                                .x
                        });
                        let old = self.col_widths[c];
                        let w = (w + 14.0).clamp(30.0, 400.0);
                        self.col_widths[c] = w;
                        if self.undo.record_width(c, old, w) {
                            self.dirty = true;
                        }
                    }
                    if let Some(ws) = done.widths {
                        // imported <col> widths — merge into the live
                        // width table (defaults fill any gap)
                        for (i, w) in ws.iter().enumerate().take(VISIBLE_COLS as usize) {
                            if *w > 0.0 {
                                self.col_widths[i] = *w;
                            }
                        }
                    }
                    self.bar_buf = self.sheet.raw(&self.selected).to_string();
                    self.busy = false;
                    self.job_rx = None;
                    self.find_dirty = true;
                    if std::mem::take(&mut self.find_advance) && succeeded {
                        self.find_step(false);
                    }
                }
            }
        }
    }

    fn resize_row_height(&mut self, ctx: &egui::Context, row: u32, height: f32) {
        if self.busy || self.sheet.row_height(row) == height {
            return;
        }
        self.run_job(
            ctx.clone(),
            "Resizing row...",
            move |mut sheet, mut undo, _cancel| {
                undo.begin_batch();
                let changed = undo.record_height(&mut sheet, row, height);
                undo.end_batch();
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Row resized".into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    fn sort_selection(&mut self, ctx: &egui::Context, options: SortDialog) {
        self.run_job(
            ctx.clone(),
            "Sorting...",
            move |mut sheet, mut undo, cancel| {
                let changed = sort_range_cancel(
                    &mut sheet,
                    &mut undo,
                    options.range,
                    options.key_offset,
                    options.descending,
                    cancel,
                );
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: if changed {
                        "Sorted range"
                    } else {
                        "Range already sorted"
                    }
                    .into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    fn show_sort_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut options) = self.sort_dialog.take() else {
            return;
        };
        let (c0, c1, r0, r1) = options.range;
        let mut open = true;
        let mut apply = false;
        egui::Window::new("Sort range")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(format!(
                    "{}:{}",
                    CellRef { col: c0, row: r0 },
                    CellRef { col: c1, row: r1 }
                ));
                ui.add_enabled_ui(!self.busy, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Sort by column");
                        egui::ComboBox::from_id_salt("sort_column")
                            .selected_text(CellRef::col_name(c0 + options.key_offset))
                            .show_ui(ui, |ui| {
                                for offset in 0..=c1 - c0 {
                                    ui.selectable_value(
                                        &mut options.key_offset,
                                        offset,
                                        CellRef::col_name(c0 + offset),
                                    );
                                }
                            });
                    });
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut options.descending, false, "Ascending");
                        ui.radio_value(&mut options.descending, true, "Descending");
                    });
                    ui.label("All selected rows are included (no header row).");
                    apply = ui.button("Sort").clicked();
                });
            });
        if apply {
            self.sort_selection(ctx, options);
        } else if open {
            self.sort_dialog = Some(options);
        }
    }

    fn refresh_find(&mut self) {
        if self.find_dirty {
            self.find_hits = Search::new(&self.find_text).find_cells(&self.sheet);
            self.find_dirty = false;
        }
    }

    fn find_step(&mut self, backwards: bool) {
        self.refresh_find();
        if let Some(hit) = next_hit(&self.find_hits, self.selected, backwards) {
            self.select(hit.col, hit.row);
            self.reveal_selection = true;
        }
    }

    fn close_find(&mut self, ctx: &egui::Context) {
        self.find_open = false;
        self.find_focus = false;
        ctx.memory_mut(|m| {
            m.surrender_focus(egui::Id::new("find_text"));
            m.surrender_focus(egui::Id::new("replace_text"));
        });
    }

    fn replace_find(&mut self, ctx: &egui::Context, all: bool) {
        if self.busy || self.find_text.is_empty() {
            return;
        }
        self.refresh_find();
        let cells = if all {
            self.find_hits.clone()
        } else if self.find_hits.contains(&self.selected) {
            vec![self.selected]
        } else {
            return;
        };
        if cells.is_empty() {
            return;
        }
        let search = Search::new(&self.find_text);
        let replacement = self.replace_text.clone();
        self.find_advance = !all;
        self.run_job(
            ctx.clone(),
            "Replacing...",
            move |mut sheet, mut undo, _cancel| {
                let changed = search.replace_cells(&mut sheet, &mut undo, &cells, &replacement);
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: format!("Replaced in {changed} cells"),
                    file_path: None,
                    dirty: (changed > 0).then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    fn find_bar(&mut self, ctx: &egui::Context) {
        if !self.find_open {
            return;
        }
        self.refresh_find();
        egui::TopBottomPanel::top("find_bar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(!self.busy, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Find");
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut self.find_text)
                                .id(egui::Id::new("find_text"))
                                .desired_width(160.0),
                        );
                        if self.find_focus && !self.busy {
                            response.request_focus();
                            self.find_focus = false;
                        }
                        if response.changed() {
                            self.find_dirty = true;
                            self.refresh_find();
                        }
                        ui.label("Replace with");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.replace_text)
                                .id(egui::Id::new("replace_text"))
                                .desired_width(160.0),
                        );
                        let current = self
                            .find_hits
                            .binary_search_by_key(&(self.selected.row, self.selected.col), |r| {
                                (r.row, r.col)
                            })
                            .ok()
                            .map(|i| i + 1)
                            .unwrap_or(0);
                        ui.label(format!("{current} of {}", self.find_hits.len()));
                        let has_hits = !self.find_hits.is_empty();
                        if ui
                            .add_enabled(has_hits, egui::Button::new("Prev"))
                            .clicked()
                        {
                            self.find_step(true);
                        }
                        if ui
                            .add_enabled(has_hits, egui::Button::new("Next"))
                            .clicked()
                        {
                            self.find_step(false);
                        }
                        if ui
                            .add_enabled(current > 0, egui::Button::new("Replace"))
                            .clicked()
                        {
                            self.replace_find(ctx, false);
                        }
                        if ui
                            .add_enabled(has_hits && !self.busy, egui::Button::new("Replace All"))
                            .clicked()
                        {
                            self.replace_find(ctx, true);
                        }
                    });
                });
                if ui.button("Close").on_hover_text("Esc").clicked() {
                    self.close_find(ctx);
                }
            });
        });
    }

    fn apply_undo(&mut self, ctx: &egui::Context, redo: bool) {
        let mut widths = self.col_widths.clone();
        self.run_job(
            ctx.clone(),
            if redo { "Redoing…" } else { "Undoing…" },
            move |mut sheet, mut undo, cancel| {
                let changed = if redo {
                    undo.redo_cancel(&mut sheet, &mut widths, cancel)
                } else {
                    undo.undo_cancel(&mut sheet, &mut widths, cancel)
                };
                if cancel.load(Ordering::Relaxed) {
                    return JobDone::cancelled();
                }
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Ready".into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                    widths: changed.then_some(widths),
                    book: None,
                }
            },
        );
    }

    fn commit(&mut self, ctx: &egui::Context) {
        let sel = self.selected;
        let buf = self.edit_buf.clone();
        self.editing = false;
        self.run_job(
            ctx.clone(),
            "Recalculating…",
            move |mut sheet, mut undo, _cancel| {
                let changed = undo.record(&mut sheet, &sel, &buf);
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Ready".into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    /// Autofill: repeat/increment the anchor's raw content down/up the
    /// dragged range — formulas get their refs shifted, numbers & dates
    /// increment stepwise, literals repeat.
    fn autofill(&mut self, ctx: &egui::Context, anchor: CellRef, target: CellRef) {
        let drow = target.row as i64 - anchor.row as i64;
        let dcol = target.col as i64 - anchor.col as i64;
        // huge fills take the guard modal before the worker starts
        if drow.unsigned_abs().max(dcol.unsigned_abs()) > HUGE_SEL {
            self.pending_big = Some(BigOp::Fill(anchor, target));
            return;
        }
        self.fill_apply(ctx, anchor, target);
    }

    /// The autofill worker — split out so the big-op modal can replay it.
    fn fill_apply(&mut self, ctx: &egui::Context, anchor: CellRef, target: CellRef) {
        self.run_job(
            ctx.clone(),
            "Filling…",
            move |mut sheet, mut undo, cancel| {
                let src_raw = sheet.raw(&anchor).to_string();
                let drow = target.row as i64 - anchor.row as i64;
                let dcol = target.col as i64 - anchor.col as i64;
                // axis with the bigger distance wins; fill only along it
                let vertical = drow.abs() >= dcol.abs();
                let (steps, dir) = if vertical {
                    (drow.unsigned_abs(), drow.signum())
                } else {
                    (dcol.unsigned_abs(), dcol.signum())
                };
                let mut changed = false;
                undo.begin_batch();
                for step in 1..=steps as i64 {
                    if step % 8192 == 0 && cancel.load(Ordering::Relaxed) {
                        undo.end_batch();
                        return JobDone::cancelled();
                    }
                    let r = CellRef {
                        col: if vertical {
                            anchor.col
                        } else {
                            (anchor.col as i64 + dir * step) as u32
                        },
                        row: if vertical {
                            (anchor.row as i64 + dir * step) as u32
                        } else {
                            anchor.row
                        },
                    };
                    let (off_c, off_r) = if vertical {
                        (0, dir * step)
                    } else {
                        (dir * step, 0)
                    };
                    let new_raw = fill_raw(&src_raw, off_c, off_r);
                    if undo.record(&mut sheet, &r, &new_raw) {
                        changed = true;
                    }
                }
                undo.end_batch();
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: format!("Filled {steps} cells"),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    /// Cell font at the grid's point size: the explicit `FONTS` face
    /// when styled, else the default face (Calibri/Segoe UI or egui's
    /// proportional fallback). Returns (font, faux_bold, faux_italic) —
    /// the faux flags when no real weight/italic face was delivered.
    fn cell_font(&self, st: Option<&Style>) -> (egui::FontId, bool, bool) {
        let (bold, italic) = (
            st.map(|s| s.bold).unwrap_or(false),
            st.map(|s| s.italic).unwrap_or(false),
        );
        let sz = st.and_then(|s| s.font_size).unwrap_or(CELL_PT) * PT2PX;
        let base = st
            .and_then(|s| s.font)
            .and_then(rustsheet::model::font_name)
            .or_else(|| self.default_face.clone());
        if let Some(base) = base {
            let variant = match (bold, italic) {
                (true, true) => format!("{base} Bold Italic"),
                (true, false) => format!("{base} Bold"),
                (false, true) => format!("{base} Italic"),
                (false, false) => base.clone(),
            };
            // Windows names italic faces "Italic" or "Oblique"
            let is_ital_face = |n: &str| n.contains("Italic") || n.contains("Oblique");
            for name in [variant.as_str(), base.as_str()] {
                if self.font_faces.contains(name) {
                    return (
                        egui::FontId::new(sz, egui::FontFamily::Name(name.into())),
                        // the base face landed but bold was asked for —
                        // no real bold face, simulate with overdraw
                        bold && !name.contains("Bold"),
                        // same for italic — painter shears the glyphs
                        italic && !is_ital_face(name),
                    );
                }
            }
        }
        (egui::FontId::proportional(sz), bold, italic)
    }

    /// Header/label font — default face at header size.
    fn header_font(&self) -> egui::FontId {
        match &self.default_face {
            Some(name) => {
                egui::FontId::new(HEADER_SZ, egui::FontFamily::Name(name.as_str().into()))
            }
            None => egui::FontId::proportional(HEADER_SZ),
        }
    }

    /// Push a color to the front of an MRU list (deduped, capped at 10 —
    /// one full palette row).
    fn remember(q: &mut std::collections::VecDeque<[u8; 3]>, c: [u8; 3]) {
        q.retain(|&x| x != c);
        q.push_front(c);
        q.truncate(10);
    }

    /// Cells the current selection covers — the >1M gate for range
    /// mutations. Counted arithmetically, never via sel_cells().
    fn sel_cell_count(&self) -> u64 {
        let (c0, c1, r0, r1) = self.sel_range();
        range_cells(c0, c1, r0, r1)
    }

    /// Selection ∩ used range plus one row/column of margin — the
    /// "Used range only" clamp of the big-selection modal.
    fn used_sel_range(&self) -> Option<(u32, u32, u32, u32)> {
        let (c0, c1, r0, r1) = self.sel_range();
        // +1 margin keeps a header row/col when the used range exists
        let has_cells = self.sheet.iter_cells().next().is_some();
        let uc = (self.sheet.max_col() + has_cells as u32).min(VISIBLE_COLS - 1);
        let ur = (self.sheet.max_row() + has_cells as u32).min(VISIBLE_ROWS - 1);
        // only the far edges clamp — a selection starting past the
        // used range has no overlap and must come back empty
        let (a, b, x, y) = (c0, c1.min(uc), r0, r1.min(ur));
        (a <= b && x <= y).then_some((a, b, x, y))
    }

    /// Which selection shape the style op is pointed at — see LineSel.
    /// A header click leaves the focus on row 0/col 0 and the anchor
    /// on the grid's far edge, which is exactly this signature.
    fn line_sel(&self) -> LineSel {
        let (c0, c1, r0, r1) = self.sel_range();
        if r0 == 0 && r1 == VISIBLE_ROWS - 1 {
            LineSel::Cols(c0, c1)
        } else if c0 == 0 && c1 == VISIBLE_COLS - 1 {
            LineSel::Rows(r0, r1)
        } else {
            LineSel::Cells
        }
    }

    /// Apply a style mutation on a worker — whole-column/row
    /// selections write line-level records, everything else loops
    /// cells with the huge-range modal as the gate. One undo step
    /// either way.
    fn restyle_sel(&mut self, ctx: &egui::Context, f: impl Fn(&mut Style) + Send + 'static) {
        if self.busy {
            return;
        }
        match self.line_sel() {
            LineSel::Cols(lo, hi) => self.line_style_apply(ctx, true, lo, hi, f),
            LineSel::Rows(lo, hi) => self.line_style_apply(ctx, false, lo, hi, f),
            LineSel::Cells => {
                if self.sel_cell_count() > HUGE_SEL {
                    self.pending_big = Some(BigOp::Style(Box::new(f)));
                    return;
                }
                self.restyle_apply(ctx, self.sel_range(), f);
            }
        }
    }

    /// Whole-column/row restyle worker — `f` merges into each line's
    /// own style record (base = the record, not resolved, so cell and
    /// cross-axis layers keep winning). `cols` picks which map.
    fn line_style_apply(
        &mut self,
        ctx: &egui::Context,
        cols: bool,
        lo: u32,
        hi: u32,
        f: impl Fn(&mut Style) + Send + 'static,
    ) {
        self.run_job(
            ctx.clone(),
            "Styling…",
            move |mut sheet, mut undo, _cancel| {
                let mut changed = false;
                undo.begin_batch();
                for line in lo..=hi {
                    let mut st = if cols {
                        sheet.col_style(line).copied()
                    } else {
                        sheet.row_style(line).copied()
                    }
                    .unwrap_or_default();
                    f(&mut st);
                    changed |= if cols {
                        undo.record_col_style(&mut sheet, line, Some(st))
                    } else {
                        undo.record_row_style(&mut sheet, line, Some(st))
                    };
                }
                undo.end_batch();
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Styled".into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    /// The restyle worker — split out so the big-op modal can replay
    /// it on a clamped selection.
    fn restyle_apply(
        &mut self,
        ctx: &egui::Context,
        range: (u32, u32, u32, u32),
        f: impl Fn(&mut Style) + Send + 'static,
    ) {
        self.run_job(
            ctx.clone(),
            "Styling…",
            move |mut sheet, mut undo, cancel| {
                let (c0, c1, r0, r1) = range;
                let mut changed = false;
                let mut n = 0u64;
                let mut cancelled = false;
                undo.begin_batch();
                'rows: for row in r0..=r1 {
                    for col in c0..=c1 {
                        n += 1;
                        if n % 8192 == 0 && cancel.load(Ordering::Relaxed) {
                            cancelled = true;
                            break 'rows;
                        }
                        let cell = CellRef { col, row };
                        // base = the cell's OWN record — writing the
                        // resolved style would flatten inherited
                        // row/col formatting into every cell
                        let mut st = sheet.cell_style(&cell).copied().unwrap_or_default();
                        f(&mut st);
                        changed |= undo.record_style(&mut sheet, &cell, Some(st));
                    }
                }
                undo.end_batch();
                if cancelled {
                    return JobDone::cancelled();
                }
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Styled".into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    /// Borders menu op — restyle_sel can't take it because outside ops
    /// need the cell's position inside the range, not just `&mut Style`.
    /// Line selections take the record path like other style ops.
    fn borders_sel(&mut self, ctx: &egui::Context, op: BorderOp) {
        if self.busy {
            return;
        }
        match self.line_sel() {
            LineSel::Cols(lo, hi) => self.borders_lines_apply(ctx, true, lo, hi, op),
            LineSel::Rows(lo, hi) => self.borders_lines_apply(ctx, false, lo, hi, op),
            LineSel::Cells => {
                if self.sel_cell_count() > HUGE_SEL {
                    self.pending_big = Some(BigOp::Border(op));
                    return;
                }
                self.borders_apply(ctx, self.sel_range(), op);
            }
        }
    }

    /// Whole-column/row border worker. A line record can only carry
    /// along-axis edges uniformly: Outside on columns = left/right
    /// edges of the first/last column, on rows = top/bottom; `All`
    /// boxes every cell on the line; `Bottom` is uniform either way.
    /// `All`/`Clear` also sweep OCCUPIED cells in scope (Excel clears
    /// cell-level borders too) — sparse, so still cheap.
    fn borders_lines_apply(
        &mut self,
        ctx: &egui::Context,
        cols: bool,
        lo: u32,
        hi: u32,
        op: BorderOp,
    ) {
        self.run_job(
            ctx.clone(),
            "Borders…",
            move |mut sheet, mut undo, cancel| {
                let mut changed = false;
                let mut cancelled = false;
                undo.begin_batch();
                for line in lo..=hi {
                    let mut st = if cols {
                        sheet.col_style(line).copied()
                    } else {
                        sheet.row_style(line).copied()
                    }
                    .unwrap_or_default();
                    match op {
                        BorderOp::All => {
                            st.borders = Some(BorderSet::all(border_edge(BorderWeight::Thin)));
                        }
                        BorderOp::Clear => st.borders = None,
                        BorderOp::Outside | BorderOp::ThickOutside => {
                            let w = if op == BorderOp::Outside {
                                BorderWeight::Thin
                            } else {
                                BorderWeight::Thick
                            };
                            let mut b = st.borders.unwrap_or_default();
                            let e = border_edge(w);
                            if cols {
                                if line == lo {
                                    b.left = Some(e);
                                }
                                if line == hi {
                                    b.right = Some(e);
                                }
                            } else {
                                if line == lo {
                                    b.top = Some(e);
                                }
                                if line == hi {
                                    b.bottom = Some(e);
                                }
                            }
                            st.borders = b.or_none();
                        }
                        BorderOp::Bottom => {
                            let mut b = st.borders.unwrap_or_default();
                            b.bottom = Some(border_edge(BorderWeight::Thin));
                            st.borders = b.or_none();
                        }
                    }
                    changed |= if cols {
                        undo.record_col_style(&mut sheet, line, Some(st))
                    } else {
                        undo.record_row_style(&mut sheet, line, Some(st))
                    };
                }
                if matches!(op, BorderOp::All | BorderOp::Clear) {
                    // cell-level borders under the records — Excel
                    // updates those too, and only occupied cells exist
                    let scope: Vec<CellRef> = sheet
                        .iter_cells()
                        .filter(|(cr, _)| {
                            if cols {
                                cr.col >= lo && cr.col <= hi
                            } else {
                                cr.row >= lo && cr.row <= hi
                            }
                        })
                        .map(|(cr, _)| *cr)
                        .collect();
                    let mut n = 0u64;
                    for cr in scope {
                        n += 1;
                        if n % 8192 == 0 && cancel.load(Ordering::Relaxed) {
                            cancelled = true;
                            break;
                        }
                        let mut st = sheet.cell_style(&cr).copied().unwrap_or_default();
                        if op == BorderOp::All {
                            st.borders = Some(BorderSet::all(border_edge(BorderWeight::Thin)));
                        } else {
                            st.borders = None;
                        }
                        let new = (st != Style::default()).then_some(st);
                        changed |= undo.record_style(&mut sheet, &cr, new);
                    }
                }
                undo.end_batch();
                if cancelled {
                    return JobDone::cancelled();
                }
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Borders applied".into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    /// The border worker — `apply_border` merges per cell inside the
    /// range; the whole range is one undo step.
    fn borders_apply(&mut self, ctx: &egui::Context, range: (u32, u32, u32, u32), op: BorderOp) {
        self.run_job(
            ctx.clone(),
            "Borders…",
            move |mut sheet, mut undo, cancel| {
                let (c0, c1, r0, r1) = range;
                let mut changed = false;
                let mut n = 0u64;
                let mut cancelled = false;
                undo.begin_batch();
                'rows: for row in r0..=r1 {
                    for col in c0..=c1 {
                        n += 1;
                        if n % 8192 == 0 && cancel.load(Ordering::Relaxed) {
                            cancelled = true;
                            break 'rows;
                        }
                        let cell = CellRef { col, row };
                        let mut st = sheet.cell_style(&cell).copied().unwrap_or_default();
                        apply_border(&mut st, col, row, range, op);
                        changed |= undo.record_style(&mut sheet, &cell, Some(st));
                    }
                }
                undo.end_batch();
                if cancelled {
                    return JobDone::cancelled();
                }
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Borders applied".into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    /// Merge & Center toggle: unmerge when the selection is exactly one
    /// merge, otherwise merge the selection rect — with a confirmation
    /// first when covered cells hold content (the dialog explains that
    /// unmerge brings it back, which is better than Excel's hard drop).
    /// Merges are a single record, not a cell loop, so there's no
    /// HUGE_SEL gate — Sheet::merge's own MAX_MERGE_CELLS bound does it.
    fn merge_sel(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        let (c0, c1, r0, r1) = self.sel_range();
        // exact-match unmerge: anchor at the range corner with the
        // same span
        let anchor = CellRef { col: c0, row: r0 };
        if let Some((w, h)) = self.sheet.merge_span(&anchor) {
            if w == c1 - c0 + 1 && h == r1 - r0 + 1 {
                self.unmerge_apply(ctx, anchor, w, h);
                return;
            }
        }
        if c0 == c1 && r0 == r1 {
            self.status = "Select a range to merge".into();
            return;
        }
        if range_cells(c0, c1, r0, r1) > rustsheet::model::MAX_MERGE_CELLS {
            // the covered->anchor index is per-cell — absurd spans are
            // refused here rather than gated by the HUGE_SEL modal
            self.status = "Merge range is too large".into();
            return;
        }
        // validate without mutating: any member already claimed by a
        // merge (covered OR another anchor) is an overlap
        let mut hidden = 0usize;
        for row in r0..=r1 {
            for col in c0..=c1 {
                let cr = CellRef { col, row };
                if self.sheet.is_covered(&cr) || self.sheet.merge_span(&cr).is_some() {
                    self.status = "Can't merge: overlaps an existing merge".into();
                    return;
                }
                if cr != anchor && !self.sheet.raw(&cr).is_empty() {
                    hidden += 1;
                }
            }
        }
        // content warnings first — merge hides covered raws (unmerge
        // or undo restores them, which is better than Excel's drop)
        if hidden > 0 {
            self.merge_confirm = Some((c0, c1, r0, r1, hidden));
        } else {
            self.merge_apply(ctx, (c0, c1, r0, r1));
        }
    }

    /// The merge worker — one Edit::Merge, no batch needed.
    fn merge_apply(&mut self, ctx: &egui::Context, range: (u32, u32, u32, u32)) {
        self.run_job(
            ctx.clone(),
            "Merging…",
            move |mut sheet, mut undo, _cancel| {
                let (c0, c1, r0, r1) = range;
                let anchor = CellRef { col: c0, row: r0 };
                let ok = undo.record_merge(&mut sheet, anchor, c1 - c0 + 1, r1 - r0 + 1);
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: if ok {
                        "Cells merged".into()
                    } else {
                        "Merge failed".into()
                    },
                    file_path: None,
                    dirty: ok.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    /// The unmerge worker — symmetric to merge_apply.
    fn unmerge_apply(&mut self, ctx: &egui::Context, anchor: CellRef, w: u32, h: u32) {
        self.run_job(
            ctx.clone(),
            "Unmerging…",
            move |mut sheet, mut undo, _cancel| {
                let ok = undo.record_unmerge(&mut sheet, anchor, w, h);
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: if ok {
                        "Cells unmerged".into()
                    } else {
                        "Unmerge failed".into()
                    },
                    file_path: None,
                    dirty: ok.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    /// Clear-format button — same shape as restyle_sel with a None style.
    fn clear_fmt(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        match self.line_sel() {
            LineSel::Cols(lo, hi) => self.clear_fmt_lines_apply(ctx, true, lo, hi),
            LineSel::Rows(lo, hi) => self.clear_fmt_lines_apply(ctx, false, lo, hi),
            LineSel::Cells => {
                if self.sel_cell_count() > HUGE_SEL {
                    self.pending_big = Some(BigOp::ClearFmt);
                    return;
                }
                self.clear_fmt_apply(ctx, self.sel_range());
            }
        }
    }

    /// Whole-column/row clear-format worker — drops the line records
    /// AND every occupied cell's style in scope (Excel clears both
    /// layers). Iterates the sparse map, not the selection area.
    fn clear_fmt_lines_apply(&mut self, ctx: &egui::Context, cols: bool, lo: u32, hi: u32) {
        self.run_job(
            ctx.clone(),
            "Clearing formats…",
            move |mut sheet, mut undo, cancel| {
                let mut changed = false;
                let mut cancelled = false;
                undo.begin_batch();
                for line in lo..=hi {
                    changed |= if cols {
                        undo.record_col_style(&mut sheet, line, None)
                    } else {
                        undo.record_row_style(&mut sheet, line, None)
                    };
                }
                let scope: Vec<CellRef> = sheet
                    .iter_cells()
                    .filter(|(cr, _)| {
                        if cols {
                            cr.col >= lo && cr.col <= hi
                        } else {
                            cr.row >= lo && cr.row <= hi
                        }
                    })
                    .map(|(cr, _)| *cr)
                    .collect();
                let mut n = 0u64;
                for cr in scope {
                    n += 1;
                    if n % 8192 == 0 && cancel.load(Ordering::Relaxed) {
                        cancelled = true;
                        break;
                    }
                    changed |= undo.record_style(&mut sheet, &cr, None);
                }
                undo.end_batch();
                if cancelled {
                    return JobDone::cancelled();
                }
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Formats cleared".into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    fn clear_fmt_apply(&mut self, ctx: &egui::Context, range: (u32, u32, u32, u32)) {
        self.run_job(
            ctx.clone(),
            "Clearing formats…",
            move |mut sheet, mut undo, cancel| {
                let (c0, c1, r0, r1) = range;
                let mut changed = false;
                let mut n = 0u64;
                let mut cancelled = false;
                undo.begin_batch();
                'rows: for row in r0..=r1 {
                    for col in c0..=c1 {
                        n += 1;
                        if n % 8192 == 0 && cancel.load(Ordering::Relaxed) {
                            cancelled = true;
                            break 'rows;
                        }
                        let cell = CellRef { col, row };
                        changed |= undo.record_style(&mut sheet, &cell, None);
                    }
                }
                undo.end_batch();
                if cancelled {
                    return JobDone::cancelled();
                }
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Formats cleared".into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    /// Delete key — clears contents over the selection on a worker.
    /// Line selections iterate the sparse cell map instead of the
    /// selection area, so a whole-column delete never hits the modal.
    fn delete_sel(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        match self.line_sel() {
            LineSel::Cols(lo, hi) => self.delete_lines_apply(ctx, true, lo, hi),
            LineSel::Rows(lo, hi) => self.delete_lines_apply(ctx, false, lo, hi),
            LineSel::Cells => {
                if self.sel_cell_count() > HUGE_SEL {
                    self.pending_big = Some(BigOp::Delete);
                    return;
                }
                self.delete_apply(ctx, self.sel_range());
            }
        }
    }

    /// Whole-column/row delete worker — only occupied cells can hold
    /// content, so clearing is a sparse sweep, not an area loop.
    fn delete_lines_apply(&mut self, ctx: &egui::Context, cols: bool, lo: u32, hi: u32) {
        self.run_job(
            ctx.clone(),
            "Recalculating…",
            move |mut sheet, mut undo, cancel| {
                let mut changed = false;
                let mut cancelled = false;
                undo.begin_batch();
                let scope: Vec<CellRef> = sheet
                    .iter_cells()
                    .filter(|(cr, _)| {
                        if cols {
                            cr.col >= lo && cr.col <= hi
                        } else {
                            cr.row >= lo && cr.row <= hi
                        }
                    })
                    .map(|(cr, _)| *cr)
                    .collect();
                let mut n = 0u64;
                for cr in scope {
                    n += 1;
                    if n % 8192 == 0 && cancel.load(Ordering::Relaxed) {
                        cancelled = true;
                        break;
                    }
                    changed |= undo.record(&mut sheet, &cr, "");
                }
                undo.end_batch();
                if cancelled {
                    return JobDone::cancelled();
                }
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Ready".into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    fn delete_apply(&mut self, ctx: &egui::Context, range: (u32, u32, u32, u32)) {
        self.run_job(
            ctx.clone(),
            "Recalculating…",
            move |mut sheet, mut undo, cancel| {
                let (c0, c1, r0, r1) = range;
                let mut changed = false;
                let mut n = 0u64;
                let mut cancelled = false;
                undo.begin_batch();
                'rows: for row in r0..=r1 {
                    for col in c0..=c1 {
                        n += 1;
                        if n % 8192 == 0 && cancel.load(Ordering::Relaxed) {
                            cancelled = true;
                            break 'rows;
                        }
                        let cell = CellRef { col, row };
                        changed |= undo.record(&mut sheet, &cell, "");
                    }
                }
                undo.end_batch();
                if cancelled {
                    return JobDone::cancelled();
                }
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Ready".into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    /// Excel's increase/decrease decimal — bumps the decimals of each
    /// selected cell's number format, keeping the format family. Cells
    /// with no format switch to Fixed(displayed±1) like Excel on General.
    fn bump_decimals(&mut self, ctx: &egui::Context, more: bool) {
        if self.busy {
            return;
        }
        match self.line_sel() {
            LineSel::Cols(lo, hi) => self.decimals_lines_apply(ctx, true, lo, hi, more),
            LineSel::Rows(lo, hi) => self.decimals_lines_apply(ctx, false, lo, hi, more),
            LineSel::Cells => {
                if self.sel_cell_count() > HUGE_SEL {
                    self.pending_big = Some(BigOp::Decimals(more));
                    return;
                }
                self.decimals_apply(ctx, self.sel_range(), more);
            }
        }
    }

    /// Whole-column/row decimal bump — a line record has no cell value
    /// to start from, so General bumps to Fixed(1)/Fixed(0). Cells
    /// with their own num_fmt keep it (cell layer wins); Excel's
    /// per-cell bump under a line selection is out of scope.
    fn decimals_lines_apply(
        &mut self,
        ctx: &egui::Context,
        cols: bool,
        lo: u32,
        hi: u32,
        more: bool,
    ) {
        self.run_job(
            ctx.clone(),
            "Decimals…",
            move |mut sheet, mut undo, _cancel| {
                let mut changed = false;
                undo.begin_batch();
                for line in lo..=hi {
                    let mut st = if cols {
                        sheet.col_style(line).copied()
                    } else {
                        sheet.row_style(line).copied()
                    }
                    .unwrap_or_default();
                    st.num_fmt = Some(decimals_nf(st.num_fmt, 0, more));
                    changed |= if cols {
                        undo.record_col_style(&mut sheet, line, Some(st))
                    } else {
                        undo.record_row_style(&mut sheet, line, Some(st))
                    };
                }
                undo.end_batch();
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Decimals".into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    fn decimals_apply(&mut self, ctx: &egui::Context, range: (u32, u32, u32, u32), more: bool) {
        self.run_job(
            ctx.clone(),
            "Decimals…",
            move |mut sheet, mut undo, cancel| {
                let (c0, c1, r0, r1) = range;
                let mut changed = false;
                let mut n = 0u64;
                let mut cancelled = false;
                undo.begin_batch();
                'rows: for row in r0..=r1 {
                    for col in c0..=c1 {
                        n += 1;
                        if n % 8192 == 0 && cancel.load(Ordering::Relaxed) {
                            cancelled = true;
                            break 'rows;
                        }
                        let cell = CellRef { col, row };
                        let st = sheet.cell_style(&cell).copied().unwrap_or_default();
                        // decimals currently shown — the start point on General
                        let shown = match sheet.value(&cell) {
                            rustsheet::model::Value::Number(v) => {
                                let s = rustsheet::model::fmt_num(*v);
                                let mant = s.split('E').next().unwrap_or(&s);
                                mant.find('.').map(|i| mant.len() - i - 1).unwrap_or(0)
                            }
                            _ => 0,
                        } as u8;
                        let nf = decimals_nf(st.num_fmt, shown, more);
                        changed |= undo.record_style(
                            &mut sheet,
                            &cell,
                            Some(Style {
                                num_fmt: Some(nf),
                                ..st
                            }),
                        );
                    }
                }
                undo.end_batch();
                if cancelled {
                    return JobDone::cancelled();
                }
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Decimals".into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    /// Width of column `c` fitted to the widest displayed cell. The worker
    /// finds the longest display text; `poll_job` measures its exact width.
    fn autofit_col(&mut self, ctx: &egui::Context, c: usize) {
        self.run_job(
            ctx.clone(),
            "Auto-fitting…",
            move |sheet, undo, _cancel| {
                let mut widest = String::new();
                for (r, cell) in sheet.iter_cells() {
                    if r.col as usize == c {
                        // resolved style — a column number format
                        // changes the measured text too
                        let t = cell.value.display_fmt(sheet.style(r).as_ref());
                        if t.chars().count() > widest.chars().count() {
                            widest = t;
                        }
                    }
                }
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Ready".into(),
                    file_path: None,
                    dirty: None,
                    col_w: Some((c, widest)),
                    widths: None,
                    book: None,
                }
            },
        );
    }

    fn start_edit(&mut self, initial: Option<String>) {
        // covered cells aren't editable — typing/F2 goes to the anchor
        // (select() normally routes here already; keyboard paths can
        // still land on covered cells)
        if self.sheet.is_covered(&self.selected) {
            let a = self.sheet.merged_anchor(&self.selected);
            self.select(a.col, a.row);
        }
        self.edit_buf = match initial {
            Some(s) => s,
            None => self.sheet.raw(&self.selected).to_string(),
        };
        self.editing = true;
    }

    fn select(&mut self, col: u32, row: u32) {
        let hit = CellRef {
            col: col.min(VISIBLE_COLS - 1),
            row: row.min(VISIBLE_ROWS - 1),
        };
        // landing on a merged area selects the merge: active cell at
        // the anchor, the range spans the merge (Excel's behavior —
        // Enter then moves past the far corner)
        let anchor = self.sheet.merged_anchor(&hit);
        if let Some((w, h)) = self.sheet.merge_span(&anchor) {
            self.selected = anchor;
            self.sel_anchor = CellRef {
                col: (anchor.col + w - 1).min(VISIBLE_COLS - 1),
                row: (anchor.row + h - 1).min(VISIBLE_ROWS - 1),
            };
        } else {
            self.selected = hit;
            self.sel_anchor = hit;
        }
        self.bar_buf = self.sheet.raw(&self.selected).to_string();
    }

    /// Move the selection focus without collapsing the range (Shift).
    fn extend_sel(&mut self, col: u32, row: u32) {
        self.selected = CellRef {
            col: col.min(VISIBLE_COLS - 1),
            row: row.min(VISIBLE_ROWS - 1),
        };
        self.bar_buf = self.sheet.raw(&self.selected).to_string();
    }

    /// (c0, c1, r0, r1) of the selection rectangle — anchor..focus.
    fn sel_range(&self) -> (u32, u32, u32, u32) {
        let (a, s) = (self.sel_anchor, self.selected);
        (
            a.col.min(s.col),
            a.col.max(s.col),
            a.row.min(s.row),
            a.row.max(s.row),
        )
    }

    fn is_range(&self) -> bool {
        self.sel_anchor != self.selected
    }

    /// Recompute the cached status-bar selection stats when the
    /// selection or the sheet revision changed — iterating occupied
    /// cells, so cost scales with sheet size, not selection area.
    fn refresh_stats(&mut self) {
        let key = (self.sel_anchor, self.selected, self.sheet_rev);
        if self.stats_key == Some(key) {
            return;
        }
        self.stats = self.sheet.sel_stats(&[self.sel_range()]);
        self.stats_key = Some(key);
    }

    fn in_sel(&self, cr: CellRef) -> bool {
        let (c0, c1, r0, r1) = self.sel_range();
        cr.col >= c0 && cr.col <= c1 && cr.row >= r0 && cr.row <= r1
    }

    /// Selection contents as a TSV block (rows → \n, cols → \t) for the
    /// clipboard — the paste path already expands TSV at the target.
    fn sel_tsv(&self) -> String {
        let (c0, c1, r0, r1) = self.sel_range();
        (r0..=r1)
            .map(|row| {
                (c0..=c1)
                    .map(|col| {
                        let cr = CellRef { col, row };
                        // covered cells have no content of their own —
                        // the merge shows the anchor's value instead
                        if self.sheet.is_covered(&cr) {
                            String::new()
                        } else {
                            self.sheet.raw(&cr).to_string()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\t")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// TSV paste worker — writes each field at anchor+offset. `cap`
    /// limits the written block when the big-op modal clamped it to
    /// the used range. Polls the job cancel flag inside the loop.
    fn paste_block(&mut self, ctx: &egui::Context, text: String, cap: Option<(u32, u32)>) {
        let anchor = self.selected;
        // internal paste? shift refs; cut is one-shot
        let clip = self.clip.clone().filter(|c| c.text == text);
        if clip.as_ref().is_some_and(|c| c.cut) {
            self.clip = None;
        }
        self.run_job(
            ctx.clone(),
            "Pasting…",
            move |mut sheet, mut undo, cancel| {
                let mut changed = false;
                let mut n = 0u64;
                let mut cancelled = false;
                undo.begin_batch();
                'rows: for (dr, line) in text.trim_end_matches('\n').split('\n').enumerate() {
                    if cap.is_some_and(|(rows, _)| dr as u32 >= rows) {
                        break;
                    }
                    for (dc, field) in line.split('\t').enumerate() {
                        if cap.is_some_and(|(_, cols)| dc as u32 >= cols) {
                            break;
                        }
                        n += 1;
                        if n % 8192 == 0 && cancel.load(Ordering::Relaxed) {
                            cancelled = true;
                            break 'rows;
                        }
                        let f = field.trim_end_matches('\r');
                        let cell = CellRef {
                            col: anchor.col + dc as u32,
                            row: anchor.row + dr as u32,
                        };
                        let out = match &clip {
                            Some(cl) => shift_raw(
                                f,
                                anchor.col as i64 - cl.range.0 as i64,
                                anchor.row as i64 - cl.range.2 as i64,
                            ),
                            None => f.to_string(),
                        };
                        if undo.record(&mut sheet, &cell, &out) {
                            changed = true;
                        }
                        // internal paste restores the copied
                        // cell's style (unstyled source clears)
                        if let Some(st) = clip
                            .as_ref()
                            .and_then(|cl| cl.styles.get(dr).and_then(|r| r.get(dc)))
                            .copied()
                        {
                            if undo.record_style(&mut sheet, &cell, st) {
                                changed = true;
                            }
                        }
                    }
                }
                if let Some(cl) = clip.filter(|c| c.cut) {
                    let (c0, c1, r0, r1) = cl.range;
                    for row in r0..=r1 {
                        for col in c0..=c1 {
                            n += 1;
                            if n % 8192 == 0 && cancel.load(Ordering::Relaxed) {
                                cancelled = true;
                                break;
                            }
                            let cell = CellRef { col, row };
                            // cut removes content AND format
                            // from the source, like Excel
                            if undo.record(&mut sheet, &cell, "") {
                                changed = true;
                            }
                            if undo.record_style(&mut sheet, &cell, None) {
                                changed = true;
                            }
                        }
                    }
                }
                undo.end_batch();
                if cancelled {
                    return JobDone::cancelled();
                }
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Pasted".into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                    widths: None,
                    book: None,
                }
            },
        );
    }

    /// Replay a guarded op after the modal's answer. `used_only` clamps
    /// the selection (or the fill/paste target) to the used range first.
    fn finish_big(&mut self, ctx: &egui::Context, used_only: bool) {
        let Some(op) = self.pending_big.take() else {
            return;
        };
        if used_only {
            let Some((c0, c1, r0, r1)) = self.used_sel_range() else {
                self.status = "Nothing in the used range".into();
                return;
            };
            match op {
                // ops bound to the selection get it clamped in place
                BigOp::Fill(anchor, target) => {
                    self.fill_apply(
                        ctx,
                        anchor,
                        CellRef {
                            col: target.col.min(c1),
                            row: target.row.min(r1),
                        },
                    );
                    return;
                }
                BigOp::Paste(text) => {
                    let cap = (r1 - r0 + 1, c1 - c0 + 1);
                    self.paste_block(ctx, text, Some(cap));
                    return;
                }
                _ => {
                    self.sel_anchor = CellRef { col: c0, row: r0 };
                    self.selected = CellRef { col: c1, row: r1 };
                    self.bar_buf = self.sheet.raw(&self.selected).to_string();
                }
            }
        }
        match op {
            BigOp::Style(f) => self.restyle_apply(ctx, self.sel_range(), f),
            BigOp::Border(op) => self.borders_apply(ctx, self.sel_range(), op),
            BigOp::Decimals(more) => self.decimals_apply(ctx, self.sel_range(), more),
            BigOp::ClearFmt => self.clear_fmt_apply(ctx, self.sel_range()),
            BigOp::Delete => self.delete_apply(ctx, self.sel_range()),
            BigOp::Fill(a, t) => self.fill_apply(ctx, a, t),
            BigOp::Paste(t) => self.paste_block(ctx, t, None),
            BigOp::Sort => {
                self.sort_dialog = Some(SortDialog {
                    range: self.sel_range(),
                    key_offset: 0,
                    descending: false,
                });
            }
        }
    }

    /// Styles over the selection range, aligned with `sel_tsv()`'s
    /// rows/columns — copied into `Clip` so pastes can restore them.
    fn sel_styles(&self) -> Vec<Vec<Option<Style>>> {
        let (c0, c1, r0, r1) = self.sel_range();
        // resolved styles — copied formatting reproduces the look at
        // the paste target even when it came from row/col records
        (r0..=r1)
            .map(|row| {
                (c0..=c1)
                    .map(|col| self.sheet.style(&CellRef { col, row }))
                    .collect()
            })
            .collect()
    }

    /// Insert/delete a whole row or column through the worker — the
    /// engine rebuilds the cell map and rewrites formula refs; recorded
    /// as one snapshot undo. Selection follows the same ref adjustment;
    /// column ops shift `col_widths` (sheet size stays fixed).
    fn grid_op(&mut self, ctx: &egui::Context, op: rustsheet::formula::GridOp, label: &str) {
        use rustsheet::formula::GridOp;
        if self.busy {
            return;
        }
        if self.editing {
            self.commit(ctx);
        }
        let map = |r: CellRef| rustsheet::formula::adjust_ref(r, op, false).unwrap_or(r);
        self.selected = map(self.selected);
        self.sel_anchor = map(self.sel_anchor);
        self.last_sel = map(self.last_sel);
        self.bar_buf = self.sheet.raw(&self.selected).to_string();
        let before_w = self.col_widths.clone();
        match op {
            GridOp::InsertCol(i) => {
                self.col_widths.insert(i as usize, COL_W);
                self.col_widths.pop();
            }
            GridOp::DeleteCol(i) => {
                self.col_widths.remove(i as usize);
                self.col_widths.push(COL_W);
            }
            _ => {}
        }
        let after_w = self.col_widths.clone();
        self.run_job(ctx.clone(), label, move |mut sheet, mut undo, _cancel| {
            let before = sheet.clone();
            match op {
                GridOp::InsertRow(i) => sheet.insert_row(i),
                GridOp::DeleteRow(i) => sheet.delete_row(i),
                GridOp::InsertCol(i) => sheet.insert_col(i),
                GridOp::DeleteCol(i) => sheet.delete_col(i),
            }
            undo.record_sheet(&before, &sheet, &before_w, &after_w);
            JobDone {
                sheet: Some(sheet),
                undo: Some(undo),
                status: "Done".into(),
                file_path: None,
                dirty: Some(true),
                col_w: None,
                widths: None,
                book: None,
            }
        });
    }

    fn open_file(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.editing = false;
        self.run_job(
            ctx.clone(),
            &format!("Loading {}…", path.display()),
            move |old_sheet, old_undo, _cancel| match load_any(&path) {
                Ok(mut book) => {
                    // extern snapshot + recalc of sheet 0 is O(cells)
                    // — do it here, off the UI thread
                    if let Some((first, rest)) = book.split_first_mut() {
                        let others: Vec<(&str, &Sheet)> =
                            rest.iter().map(|(n, s, _)| (n.as_str(), s)).collect();
                        first.1.set_extern(first.0.as_str(), &others);
                    }
                    JobDone {
                        sheet: None,
                        undo: Some(UndoStack::new()),
                        status: format!("Loaded {}", path.display()),
                        file_path: Some(path),
                        dirty: Some(false),
                        col_w: None,
                        widths: None,
                        book: Some(book),
                    }
                }
                Err(e) => JobDone {
                    sheet: Some(old_sheet),
                    undo: Some(old_undo),
                    status: format!("Open failed: {e}"),
                    file_path: None,
                    dirty: None,
                    col_w: None,
                    widths: None,
                    book: None,
                },
            },
        );
    }

    /// Swap the live sheet state with a parked tab's.
    fn switch_tab(&mut self, ctx: &egui::Context, to: usize) {
        if to == self.active_tab || self.busy || to >= self.tabs.len() {
            return;
        }
        if self.editing {
            self.commit(ctx);
        }
        if self.busy {
            // committing the edit just queued a worker — swapping now
            // would park the NEW tab and land the job's sheet on it
            return;
        }
        self.park_active();
        self.unpark(to);
        self.status = self.tabs[to].name.clone();
        self.sync_extern();
    }

    /// Per-doc title shown in the doc tab strip and the confirm
    /// dialog: the file's name, or "Untitled N".
    fn doc_title(&self, i: usize) -> String {
        // a stale parked index can reach us via a pending
        // Confirm::CloseDoc whose doc was closed by another path first
        let (path, n) = if i == self.active_doc {
            (&self.file_path, self.untitled)
        } else if let Some(d) = self.docs.get(i) {
            (&d.file_path, d.untitled)
        } else {
            return String::new();
        };
        path.as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("Untitled {n}"))
    }

    fn doc_dirty(&self, i: usize) -> bool {
        if i == self.active_doc {
            self.dirty
        } else {
            self.docs.get(i).is_some_and(|d| d.dirty)
        }
    }

    /// First parked document with unsaved changes — the window-close
    /// flow prompts it after the active doc.
    fn first_dirty_parked(&self) -> Option<usize> {
        self.docs.iter().position(|d| d.dirty)
    }

    /// Drop half-finished interactions so they can't leak into another
    /// document. The in-cell edit is DISCARDED, not committed: a commit
    /// queues a worker whose result would land on whichever doc is
    /// active when it finishes — that's exactly the cross-doc write
    /// this reset prevents.
    fn reset_doc_transients(&mut self) {
        self.editing = false;
        self.bar_focus = false;
        self.sel_drag = false;
        self.suppress_click = false;
        self.fill_drag = None;
        self.resize_col = None;
        self.resize_row = None;
        self.grid_menu = None;
        self.hdr_drag = 0;
        self.sb_drag = 0;
        self.pending_big = None;
        self.merge_confirm = None;
        self.sort_dialog = None;
        self.reveal_selection = false;
        self.find_advance = false;
        self.stats_key = None;
    }

    /// Snapshot the live doc fields into the active slot (which then
    /// holds a complete DocTab).
    fn park_doc(&mut self) {
        self.docs[self.active_doc] = DocTab {
            sheet: std::mem::replace(&mut self.sheet, Sheet::new()),
            undo: std::mem::take(&mut self.undo),
            col_widths: std::mem::take(&mut self.col_widths),
            tabs: std::mem::take(&mut self.tabs),
            active_tab: self.active_tab,
            sel: self.selected,
            sel_anchor: self.sel_anchor,
            scroll: self.scroll,
            last_sel: self.last_sel,
            file_path: self.file_path.take(),
            dirty: self.dirty,
            bar_buf: std::mem::take(&mut self.bar_buf),
            find_hits: std::mem::take(&mut self.find_hits),
            find_dirty: self.find_dirty,
            untitled: self.untitled,
            sheet_rev: self.sheet_rev,
        };
    }

    /// Move a parked doc's state into the live fields, leaving a
    /// default placeholder in the slot. No sync_extern: a parked doc is
    /// self-consistent (its extern map was synced before parking).
    fn unpark_doc(&mut self, to: usize) {
        let d = std::mem::replace(&mut self.docs[to], DocTab::default());
        self.sheet = d.sheet;
        self.undo = d.undo;
        self.col_widths = d.col_widths;
        self.tabs = d.tabs;
        self.active_tab = d.active_tab;
        self.selected = d.sel;
        self.sel_anchor = d.sel_anchor;
        self.scroll = d.scroll;
        self.last_sel = d.last_sel;
        self.file_path = d.file_path;
        self.dirty = d.dirty;
        self.bar_buf = d.bar_buf;
        self.find_hits = d.find_hits;
        self.find_dirty = d.find_dirty;
        self.untitled = d.untitled;
        self.sheet_rev = d.sheet_rev;
        self.active_doc = to;
    }

    /// Show document `to`. Blocked while busy: a worker's JobDone
    /// always lands on the LIVE fields, and switching mid-job would
    /// apply it to the wrong doc.
    fn switch_doc(&mut self, to: usize) {
        if to == self.active_doc || self.busy || to >= self.docs.len() {
            return;
        }
        self.reset_doc_transients();
        self.park_doc();
        self.unpark_doc(to);
        self.status = self.doc_title(to);
    }

    /// Ctrl+Tab / Ctrl+Shift+Tab cycling.
    fn cycle_doc(&mut self, fwd: bool) {
        if self.busy || self.docs.len() <= 1 {
            return;
        }
        let n = self.docs.len() as isize;
        let to = if fwd {
            (self.active_doc as isize + 1).rem_euclid(n)
        } else {
            (self.active_doc as isize - 1).rem_euclid(n)
        };
        self.switch_doc(to as usize);
    }

    /// Ctrl+PgDn/PgUp and Ctrl+` cycling within the active doc.
    fn cycle_tab(&mut self, ctx: &egui::Context, fwd: bool) {
        if self.busy || self.tabs.len() <= 1 {
            return;
        }
        let n = self.tabs.len() as isize;
        let to = if fwd {
            (self.active_tab as isize + 1).rem_euclid(n)
        } else {
            (self.active_tab as isize - 1).rem_euclid(n)
        };
        self.switch_tab(ctx, to as usize);
    }

    /// [x] on doc tab `i`. A dirty doc prompts first — switching to it
    /// when it's parked so the save/discard dialog always acts on the
    /// active doc's flat fields (like Confirm::Exit does).
    fn close_doc(&mut self, i: usize) {
        if self.busy || i >= self.docs.len() {
            return;
        }
        if self.doc_dirty(i) {
            if i != self.active_doc {
                self.switch_doc(i);
            }
            self.confirm = Some(Confirm::CloseDoc(self.active_doc));
            return;
        }
        self.close_doc_now(i);
    }

    /// Close doc `i` unconditionally. The last doc is replaced by a
    /// fresh Untitled so `docs` is never empty (invariant for the
    /// park/unpark swap). Closing a PARKED doc leaves the live fields
    /// alone — only the active index is adjusted; unparking over a
    /// live doc would silently destroy its state.
    fn close_doc_now(&mut self, i: usize) {
        if self.busy || i >= self.docs.len() {
            // the stale index case: a Confirm::CloseDoc answer can
            // arrive after another doc closed and shifted the list
            return;
        }
        self.reset_doc_transients();
        let name = self.doc_title(i);
        if i == self.active_doc {
            // park first so the slot holds a complete DocTab, then drop it
            self.park_doc();
        }
        self.docs.remove(i);
        if self.docs.is_empty() {
            self.untitled_count += 1;
            let mut fresh = DocTab::default();
            fresh.untitled = self.untitled_count;
            self.docs.push(fresh);
        }
        if i == self.active_doc {
            // activate the neighbour that shifted into this slot
            let to = i.min(self.docs.len() - 1);
            self.unpark_doc(to);
        } else if i < self.active_doc {
            self.active_doc -= 1;
        }
        self.status = format!("Closed {name}");
    }

    /// File→New: park the current document and open a fresh Untitled
    /// doc tab — the old one stays open, so no save prompt is needed.
    fn new_doc(&mut self) {
        if self.busy {
            return;
        }
        self.reset_doc_transients();
        self.park_doc();
        self.untitled_count += 1;
        let mut d = DocTab::default();
        d.untitled = self.untitled_count;
        self.docs.push(d);
        self.unpark_doc(self.docs.len() - 1);
        self.status = "New document".into();
    }

    /// Open `path` in a new doc tab — except when the current doc is
    /// the pristine empty Untitled (Excel's behavior of reusing the
    /// blank window), or when the file is already open (its tab just
    /// gets focused). A pick during a running job queues so rapid
    /// opens happen one after another instead of being dropped.
    fn open_doc(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.busy {
            if !self.pending_opens.contains(&path) {
                self.pending_opens.push_back(path.clone());
            }
            // name the file just queued + the total — not the previous
            // status again (that grew "… queued (1) queued (2)")
            self.status = format!(
                "{} queued ({} in queue)",
                path.display(),
                self.pending_opens.len()
            );
            return;
        }
        // already open in a tab — focus it, don't load a second copy.
        // Queued picks reach this through drain once the job lands,
        // which is also what makes a "re-open while busy" switch work.
        // The live doc's path is self.file_path (its docs slot is a
        // placeholder); parked docs keep theirs.
        if self.file_path.as_deref() == Some(path.as_path()) {
            self.pending_opens.retain(|p| p != &path);
            self.status = format!("{} already open", self.doc_title(self.active_doc));
            return;
        }
        if let Some(i) = self
            .docs
            .iter()
            .position(|d| d.file_path.as_deref() == Some(path.as_path()))
        {
            self.pending_opens.retain(|p| p != &path);
            self.switch_doc(i); // i != active_doc: parked slot has the path
            return;
        }
        let pristine = self.file_path.is_none()
            && !self.dirty
            && self.sheet.iter_cells().next().is_none()
            && self.docs.len() == 1;
        if !pristine {
            self.new_doc();
            if self.busy {
                // new_doc refused (shouldn't happen — we checked above)
                return;
            }
        }
        self.open_file(ctx, path);
    }

    /// Pop one queued open now that the last job has landed — opening
    /// re-busies the app, so the rest of the queue drains one per
    /// completion.
    fn drain_pending_open(&mut self, ctx: &egui::Context) {
        if !self.busy {
            if let Some(path) = self.pending_opens.pop_front() {
                self.open_doc(ctx, path);
            }
        }
    }

    /// Abandon the running job: the receiver drops so the worker's
    /// result send fails and lands nowhere. Flag-aware loops still get
    /// the abort flag (they exit early, saving CPU); uninterruptible
    /// work like file loads finishes detached and is discarded.
    fn detach_job(&mut self) {
        if let Some(c) = &self.job_cancel {
            c.store(true, Ordering::Relaxed);
        }
        self.job_rx = None;
        self.job_cancel = None;
        self.job_started = None;
        self.busy = false;
        self.find_advance = false;
    }

    /// Move the live sheet state into the active tab's slot, keeping
    /// the slot's name.
    fn park_active(&mut self) {
        let name = self.tabs[self.active_tab].name.clone();
        self.tabs[self.active_tab] = SheetTab {
            name,
            sheet: std::mem::replace(&mut self.sheet, Sheet::new()),
            undo: std::mem::take(&mut self.undo),
            col_widths: std::mem::take(&mut self.col_widths),
            sel: self.selected,
            scroll: self.scroll,
        };
    }

    /// Move a parked tab's state into the live fields, leaving only
    /// its name in the slot.
    fn unpark(&mut self, to: usize) {
        let mut t = SheetTab::default();
        std::mem::swap(&mut t, &mut self.tabs[to]);
        self.tabs[to].name = t.name.clone();
        self.sheet = t.sheet;
        self.undo = t.undo;
        self.col_widths = t.col_widths;
        self.sheet_rev += 1;
        self.active_tab = to;
        self.select(t.sel.col, t.sel.row);
        self.scroll = t.scroll;
        self.last_sel = self.selected;
    }

    /// Point the live sheet's `Sheet2!A1` map at the parked tabs'
    /// cached values. Called whenever the workbook shape or the
    /// displayed sheet changes — parked sheets refresh on switch-in.
    fn sync_extern(&mut self) {
        self.resize_row = None;
        self.sort_dialog = None;
        self.find_dirty = true;
        let self_name = self.tabs[self.active_tab].name.clone();
        let others: Vec<(&str, &Sheet)> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != self.active_tab)
            .map(|(_, t)| (t.name.as_str(), &t.sheet))
            .collect();
        self.sheet.set_extern(&self_name, &others);
        self.sheet_rev += 1;
    }

    /// Remove tab `i` (never the last one). Formulas referencing it
    /// die as `#REF!`, like Excel.
    fn delete_tab(&mut self, ctx: &egui::Context, i: usize) {
        if self.busy || self.tabs.len() <= 1 || i >= self.tabs.len() {
            return;
        }
        if self.editing {
            self.commit(ctx);
        }
        if self.busy {
            // the commit's worker is in flight — its JobDone must land
            // on the live fields before the tab list is reshuffled
            return;
        }
        // park so every sheet (incl. the live one) sits in `tabs`
        self.park_active();
        let dead = self.tabs.remove(i).name;
        for t in &mut self.tabs {
            retarget_formulas(&mut t.sheet, &dead, None);
        }
        let to = if i > self.active_tab {
            self.active_tab
        } else if i < self.active_tab {
            self.active_tab - 1
        } else {
            i.min(self.tabs.len() - 1)
        };
        self.unpark(to);
        self.dirty = true;
        self.status = format!("Deleted {dead}");
        self.sync_extern();
    }

    /// Rename tab `i` (unique, non-empty) and rewrite `Old!A1` refs
    /// in every sheet, like Excel does.
    fn commit_rename(&mut self, i: usize, new_name: String) {
        let new_name = new_name.trim();
        if i >= self.tabs.len() || new_name.is_empty() {
            return;
        }
        let old = self.tabs[i].name.clone();
        if old == new_name {
            return;
        }
        if self
            .tabs
            .iter()
            .enumerate()
            .any(|(j, t)| j != i && t.name.eq_ignore_ascii_case(new_name))
        {
            self.status = format!("Name \"{new_name}\" already used");
            return;
        }
        self.tabs[i].name = new_name.to_string();
        for (j, t) in self.tabs.iter_mut().enumerate() {
            if j == self.active_tab {
                retarget_formulas(&mut self.sheet, &old, Some(new_name));
            } else {
                retarget_formulas(&mut t.sheet, &old, Some(new_name));
            }
        }
        self.dirty = true;
        self.status = format!("{old} → {new_name}");
        self.sync_extern();
    }

    /// Append a fresh tab named SheetN (first free N) and activate it.
    fn add_tab(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        let name = (1usize..)
            .map(|i| format!("Sheet{i}"))
            .find(|n| !self.tabs.iter().any(|t| t.name == *n))
            .unwrap();
        self.tabs.push(SheetTab::new(name));
        self.switch_tab(ctx, self.tabs.len() - 1);
        self.dirty = true;
    }

    /// Save to the current path, or prompt for one. Returns true when the
    /// document was actually saved (used to decide whether it's OK to exit).
    fn save_current(&mut self) -> bool {
        let path = self.file_path.clone().or_else(|| {
            rfd::FileDialog::new()
                .add_filter("CSV", &["csv"])
                .set_file_name("sheet.csv")
                .save_file()
        });
        match path {
            Some(p) => {
                self.save_file(p);
                !self.dirty // save_file clears dirty only on success
            }
            None => false,
        }
    }

    fn save_file(&mut self, path: PathBuf) {
        let r = if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("xlsx"))
        {
            // the active slot's data lives on self.sheet — borrowed
            // separately so all tabs serialize from one slice
            let book: Vec<(&str, &Sheet, &[f32])> = self
                .tabs
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    if i == self.active_tab {
                        (t.name.as_str(), &self.sheet, self.col_widths.as_slice())
                    } else {
                        (t.name.as_str(), &t.sheet, t.col_widths.as_slice())
                    }
                })
                .collect();
            rustsheet::xlsx_io::save_file(&path, &book)
        } else {
            csv_io::save_file(&self.sheet, &path).map_err(|e| e.to_string())
        };
        match r {
            Ok(()) => {
                self.file_path = Some(path.clone());
                self.dirty = false;
                self.status = format!("Saved {}", path.display());
            }
            Err(e) => self.status = format!("Save failed: {e}"),
        }
    }

    fn export_file(&mut self, path: PathBuf) {
        match csv_io::export_computed_file(&self.sheet, &path) {
            Ok(()) => self.status = format!("Exported {}", path.display()),
            Err(e) => self.status = format!("Export failed: {e}"),
        }
    }
}

impl eframe::App for SheetApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.set_visuals(egui::Visuals::light());
        // egui's floating scrollbars fade out until hovered — users
        // can't tell a combo list overflows. Classic persistent bars.
        ctx.style_mut(|s| {
            s.spacing.scroll.floating = false;
            // smaller chrome text than egui's 14px defaults — Excel's UI
            // chrome is ~9pt; widgets center it vertically themselves
            for (style, size) in [
                (egui::TextStyle::Body, UI_SZ),
                (egui::TextStyle::Button, UI_SZ),
                (egui::TextStyle::Small, UI_SZ - 2.0),
                (egui::TextStyle::Heading, UI_SZ + 6.0),
            ] {
                s.text_styles
                    .insert(style, egui::FontId::proportional(size));
            }
            s.text_styles
                .insert(egui::TextStyle::Monospace, egui::FontId::monospace(UI_SZ));
        });
        // window title: doc name (file or "Untitled N"), `*` on dirty
        let title = format!(
            "{}{} — RustSheet",
            if self.dirty { "*" } else { "" },
            self.doc_title(self.active_doc)
        );
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
        self.poll_job(ctx);
        // files picked while a job ran open now, one per completion
        self.drain_pending_open(ctx);
        // merge faces discovered by the background font scan
        if let Some(rx) = &self.font_rx {
            match rx.try_recv() {
                Ok(scan) => {
                    self.font_faces.extend(scan.faces);
                    self.font_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.font_rx = None,
            }
        }

        // intercept the window close button when any document has
        // unsaved changes — parked dirty docs get switched in one at a
        // time so the dialog can save/discard them like the active one
        if ctx.input(|i| i.viewport().close_requested()) {
            let dirty_elsewhere = !self.busy && self.first_dirty_parked().is_some();
            if (self.dirty || dirty_elsewhere) && self.confirm.is_none() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                if !self.dirty {
                    if let Some(i) = self.first_dirty_parked() {
                        self.switch_doc(i);
                    }
                }
                if self.dirty {
                    self.confirm = Some(Confirm::Exit);
                }
            }
        }
        // ---- global keys ----
        let ctrl = ctx.input(|i| i.modifiers.ctrl);
        let shift = ctx.input(|i| i.modifiers.shift);
        // consumed BEFORE any widget is created: a focused TextEdit or
        // scroll region would otherwise eat these. Ctrl+Tab cycles
        // documents, Ctrl+PgDn/PgUp and Ctrl+` cycle the doc's sheets
        // (` is the laptop-friendly alias for keyboards without PgUp).
        if ctx.input_mut(|i| {
            i.consume_key(
                egui::Modifiers {
                    ctrl: true,
                    shift: true,
                    ..egui::Modifiers::NONE
                },
                egui::Key::Tab,
            )
        }) {
            self.cycle_doc(false);
        } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::Tab)) {
            self.cycle_doc(true);
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::PageDown)) {
            self.cycle_tab(ctx, true);
        } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::PageUp)) {
            self.cycle_tab(ctx, false);
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::Backtick)) {
            self.cycle_tab(ctx, !shift);
        }
        if self.sort_dialog.is_some()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.sort_dialog = None;
        }
        if !self.busy && ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::F)) {
            if self.editing {
                self.commit(ctx);
            } else if self.bar_focus && self.bar_buf != self.sheet.raw(&self.selected) {
                self.edit_buf = self.bar_buf.clone();
                self.commit(ctx);
            }
            self.bar_focus = false;
            self.find_open = true;
            self.find_focus = true;
            self.find_dirty = true;
        }
        if self.find_open
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.close_find(ctx);
        } else if self.find_open
            && self.sort_dialog.is_none()
            && !self.busy
            && !self.editing
            && !self.bar_focus
            && self.rename_idx.is_none()
        {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::Enter)) {
                self.find_step(true);
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
                self.find_step(false);
            }
        }

        if !self.busy && ctrl && ctx.input(|i| i.key_pressed(egui::Key::Z)) {
            // Ctrl+Shift+Z = redo; an empty stack must not even start
            // the undo job — it flickers the UI for nothing
            if (shift && self.undo.can_redo()) || (!shift && self.undo.can_undo()) {
                self.apply_undo(ctx, shift);
            }
        }
        if !self.busy && ctrl && ctx.input(|i| i.key_pressed(egui::Key::Y)) {
            if self.undo.can_redo() {
                self.apply_undo(ctx, true);
            }
        }

        // ---- toolbar ----
        egui::TopBottomPanel::top("menu").show(ctx, |ui| {
            ui.horizontal(|ui| {
                // New-doc lives on the doc strip's "+" — no toolbar
                // button here
                if icon_button(ui, ToolbarAction::Open)
                    .on_hover_text("Open CSV")
                    .clicked()
                {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("Spreadsheet", &["csv", "xlsx"])
                        .pick_file()
                    {
                        self.open_doc(ctx, p);
                    }
                }
                if icon_button(ui, ToolbarAction::Save)
                    .on_hover_text("Save")
                    .clicked()
                {
                    if let Some(p) = self.file_path.clone() {
                        self.save_file(p);
                    } else if let Some(p) = rfd::FileDialog::new()
                        .add_filter("CSV", &["csv"])
                        .set_file_name("sheet.csv")
                        .save_file()
                    {
                        self.save_file(p);
                    }
                }
                if icon_button(ui, ToolbarAction::SaveAs)
                    .on_hover_text("Save As…")
                    .clicked()
                {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("CSV", &["csv"])
                        .set_file_name("sheet.csv")
                        .save_file()
                    {
                        self.save_file(p);
                    }
                }
                if icon_button(ui, ToolbarAction::Export)
                    .on_hover_text("Export computed CSV")
                    .clicked()
                {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("CSV", &["csv"])
                        .set_file_name("computed.csv")
                        .save_file()
                    {
                        self.export_file(p);
                    }
                }
                ui.separator();
                let undo_tip = self
                    .undo
                    .undo_desc()
                    .map(|d| format!("Undo {d}"))
                    .unwrap_or_else(|| "Nothing to undo".into());
                let undo_on = self.undo.can_undo() && !self.busy;
                if ui
                    .add_enabled_ui(undo_on, |ui| icon_button(ui, ToolbarAction::Undo))
                    .inner
                    .on_hover_text(undo_tip)
                    .clicked()
                {
                    self.apply_undo(ctx, false);
                }
                let redo_tip = self
                    .undo
                    .redo_desc()
                    .map(|d| format!("Redo {d}"))
                    .unwrap_or_else(|| "Nothing to redo".into());
                let redo_on = self.undo.can_redo() && !self.busy;
                if ui
                    .add_enabled_ui(redo_on, |ui| icon_button(ui, ToolbarAction::Redo))
                    .inner
                    .on_hover_text(redo_tip)
                    .clicked()
                {
                    self.apply_undo(ctx, true);
                }
                ui.separator();
                // ---- cell formatting ----
                // font family combo — type to filter the list or Enter
                // any family name (uninstalled workbook fonts accepted,
                // they just render with the fallback face)
                {
                    let cur_font = self
                        .sheet
                        .style(&self.selected)
                        .and_then(|s| s.font)
                        .and_then(rustsheet::model::font_name)
                        .unwrap_or_else(|| "Default".to_string());
                    let mut new_font: Option<Option<u8>> = None;
                    let mut commit_text = false;
                    let combo = egui::ComboBox::from_id_salt("cell_font")
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .width(140.0)
                        .height(300.0)
                        .selected_text(&cur_font)
                        .show_ui(ui, |ui| {
                            // fixed dropdown height — a filtered list
                            // shouldn't shrink the open popup
                            ui.set_min_height(300.0);
                            let re = ui.add(
                                egui::TextEdit::singleline(&mut self.font_buf)
                                    .hint_text(cur_font.as_str())
                                    .desired_width(120.0),
                            );
                            if re.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                && !self.font_buf.trim().is_empty()
                            {
                                commit_text = true;
                            }
                            ui.separator();
                            let filter = self.font_buf.trim().to_lowercase();
                            if filter.is_empty()
                                && ui
                                    .selectable_label(cur_font == "Default", "Default")
                                    .clicked()
                            {
                                new_font = Some(None);
                            }
                            for name in rustsheet::model::font_list() {
                                if !filter.is_empty() && !name.to_lowercase().contains(&filter) {
                                    continue;
                                }
                                // preview in the face only when one is
                                // loaded; a registered-but-uninstalled
                                // name (typed by the user or from a
                                // workbook) still gets listed
                                let rt = if self.font_faces.contains(name.as_str()) {
                                    egui::RichText::new(name.clone())
                                        .family(egui::FontFamily::Name(name.clone().into()))
                                } else {
                                    egui::RichText::new(name.clone())
                                };
                                if ui.selectable_label(cur_font == name, rt).clicked() {
                                    new_font = Some(rustsheet::model::font_index(&name));
                                }
                            }
                        });
                    // closed popup → drop stale filter text so the list
                    // isn't hidden next time
                    if combo.inner.is_none() {
                        self.font_buf.clear();
                    }
                    if commit_text {
                        let name = self.font_buf.trim().to_string();
                        if let Some(i) = rustsheet::model::register_font_family(&name) {
                            new_font = Some(Some(i));
                        }
                        ui.memory_mut(|m| m.close_popup());
                    }
                    if let Some(f) = new_font {
                        self.font_buf.clear();
                        self.restyle_sel(ctx, move |s| s.font = f);
                    }
                }
                // font size combo — type any pt value or pick from
                // Excel's standard list; "11" shows for cells with no
                // explicit size
                {
                    let cur_sz = self.sheet.style(&self.selected).and_then(|s| s.font_size);
                    let cur_label = pt_label(cur_sz.unwrap_or(CELL_PT));
                    let mut new_sz = None;
                    let mut commit = false;
                    let combo = egui::ComboBox::from_id_salt("cell_font_sz")
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .width(56.0)
                        .height(300.0)
                        .selected_text(&cur_label)
                        .show_ui(ui, |ui| {
                            ui.set_min_height(300.0);
                            let re = ui.add(
                                egui::TextEdit::singleline(&mut self.size_buf)
                                    .hint_text(&cur_label)
                                    .desired_width(46.0),
                            );
                            if re.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                commit = true;
                            }
                            ui.separator();
                            for &sz in FONT_SIZES {
                                if ui
                                    .selectable_label(cur_sz == Some(sz), pt_label(sz))
                                    .clicked()
                                {
                                    new_sz = Some(sz);
                                }
                            }
                        });
                    if combo.inner.is_none() {
                        self.size_buf.clear();
                    }
                    if commit {
                        if let Ok(v) = self.size_buf.trim().parse::<f32>() {
                            if (4.0..=72.0).contains(&v) {
                                new_sz = Some(v);
                            }
                        }
                        ui.memory_mut(|m| m.close_popup());
                    }
                    if new_sz.is_some() {
                        self.size_buf.clear();
                    }
                    if let Some(sz) = new_sz {
                        self.restyle_sel(ctx, move |s| s.font_size = Some(sz));
                    }
                }
                let cur_bold = self
                    .sheet
                    .style(&self.selected)
                    .map(|s| s.bold)
                    .unwrap_or(false);
                if ui
                    .add(
                        egui::Button::new(egui::RichText::new("B").strong())
                            .selected(cur_bold)
                            .frame(true),
                    )
                    .on_hover_text("Bold")
                    .clicked()
                {
                    self.restyle_sel(ctx, move |s| s.bold = !s.bold);
                }
                let cur_italic = self
                    .sheet
                    .style(&self.selected)
                    .map(|s| s.italic)
                    .unwrap_or(false);
                if ui
                    .add(
                        egui::Button::new(egui::RichText::new("I").italics())
                            .selected(cur_italic)
                            .frame(true),
                    )
                    .on_hover_text("Italic")
                    .clicked()
                {
                    self.restyle_sel(ctx, move |s| s.italic = !s.italic);
                }
                if let Some(c) = color_picker_button(
                    ui,
                    "pick_text",
                    &mut self.pick_text,
                    &self.recent_text,
                    "Text color",
                    "Automatic",
                ) {
                    if let Some(c) = c {
                        self.restyle_sel(ctx, move |s| s.text_color = Some(c));
                        Self::remember(&mut self.recent_text, c);
                    } else {
                        self.restyle_sel(ctx, move |s| s.text_color = None);
                    }
                }
                if let Some(c) = color_picker_button(
                    ui,
                    "pick_fill",
                    &mut self.pick_fill,
                    &self.recent_fill,
                    "Fill color",
                    "No fill",
                ) {
                    if let Some(c) = c {
                        self.restyle_sel(ctx, move |s| s.fill_color = Some(c));
                        Self::remember(&mut self.recent_fill, c);
                    } else {
                        self.restyle_sel(ctx, move |s| s.fill_color = None);
                    }
                }
                let cur_align = self.sheet.style(&self.selected).and_then(|s| s.align);
                for (a, tip) in [
                    (rustsheet::model::HAlign::Left, "Align left"),
                    (rustsheet::model::HAlign::Center, "Align center"),
                    (rustsheet::model::HAlign::Right, "Align right"),
                ] {
                    if align_button(ui, a, cur_align == Some(a))
                        .on_hover_text(tip)
                        .clicked()
                    {
                        self.restyle_sel(ctx, move |s| {
                            s.align = if s.align == Some(a) { None } else { Some(a) }
                        });
                    }
                }
                if let Some(op) = borders_button(ui) {
                    self.borders_sel(ctx, op);
                }
                {
                    // the button lights up only when the selection IS
                    // one merge — clicking then unmerges
                    let (mc0, mc1, mr0, mr1) = self.sel_range();
                    let merged_here = self
                        .sheet
                        .merge_span(&CellRef { col: mc0, row: mr0 })
                        .is_some_and(|(w, h)| w == mc1 - mc0 + 1 && h == mr1 - mr0 + 1);
                    if merge_button(ui, merged_here)
                        .on_hover_text("Merge & Center")
                        .clicked()
                    {
                        self.merge_sel(ctx);
                    }
                }
                // number-format combo — presets plus a free-text code
                // typed in Excel syntax (parsed by its shape; e.g.
                // `#,##0 "kg"` falls back to the grouped form)
                {
                    let cur_nf = self.sheet.style(&self.selected).and_then(|s| s.num_fmt);
                    let cur_lbl = cur_nf
                        .map(|f| f.label())
                        .unwrap_or_else(|| "General".into());
                    let mut new_nf: Option<Option<rustsheet::model::NumFmt>> = None;
                    let mut commit = false;
                    let combo = egui::ComboBox::from_id_salt("num_fmt")
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .width(78.0)
                        .height(300.0)
                        .selected_text(&cur_lbl)
                        .show_ui(ui, |ui| {
                            ui.set_min_height(300.0);
                            // match the font dropdown's width — the short
                            // fmt labels alone leave it ~100px narrower
                            ui.set_min_width(180.0);
                            let re = ui.add(
                                egui::TextEdit::singleline(&mut self.fmt_buf)
                                    .hint_text(&cur_lbl)
                                    .desired_width(90.0),
                            );
                            if re.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                commit = true;
                            }
                            ui.separator();
                            if ui.selectable_label(cur_nf.is_none(), "General").clicked() {
                                new_nf = Some(None);
                            }
                            for group in rustsheet::model::NumFmt::PRESET_GROUPS {
                                ui.separator();
                                for f in *group {
                                    if ui.selectable_label(cur_nf == Some(*f), f.label()).clicked()
                                    {
                                        new_nf = Some(Some(*f));
                                    }
                                }
                            }
                        });
                    if combo.inner.is_none() {
                        // next open pre-fills the field with the current
                        // code — tweaking a format starts from its text
                        self.fmt_buf = cur_nf.map(|f| f.xlsx_code()).unwrap_or_default();
                    }
                    if commit {
                        let t = self.fmt_buf.trim();
                        if t.is_empty() {
                            new_nf = Some(None);
                        } else if let Some(f) = rustsheet::xlsx_io::parse_fmt_code(t) {
                            new_nf = Some(Some(f));
                        }
                        ui.memory_mut(|m| m.close_popup());
                    }
                    if let Some(f) = new_nf {
                        // leave the just-picked code in the field too
                        self.fmt_buf = f.map(|nf| nf.xlsx_code()).unwrap_or_default();
                        self.restyle_sel(ctx, move |s| s.num_fmt = f);
                    }
                }
                // increase/decrease decimal — Excel's .0± steppers
                for (more, tip) in [(true, "Increase decimal"), (false, "Decrease decimal")] {
                    if decimal_button(ui, more).on_hover_text(tip).clicked() && !self.busy {
                        self.bump_decimals(ctx, more);
                    }
                }
                if clear_format_button(ui)
                    .on_hover_text("Clear formatting")
                    .clicked()
                    && !self.busy
                {
                    self.clear_fmt(ctx);
                }
                if ui
                    .add_enabled(
                        self.is_range() && !self.busy && !self.editing && !self.bar_focus,
                        egui::Button::new("Sort..."),
                    )
                    .on_hover_text("Sort rows within the selected range")
                    .clicked()
                {
                    if self.sel_cell_count() > HUGE_SEL {
                        self.pending_big = Some(BigOp::Sort);
                    } else {
                        self.sort_dialog = Some(SortDialog {
                            range: self.sel_range(),
                            key_offset: 0,
                            descending: false,
                        });
                    }
                }
                // help button pinned to the right edge of the toolbar
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button(egui::RichText::new("?").strong())
                        .on_hover_text("Help / About")
                        .clicked()
                    {
                        self.show_help = true;
                    }
                });
            });
        });

        // ---- document tabs (top panels stack in declaration order,
        // so this lands directly under the menu toolbar). Hidden for
        // a single doc — one Untitled is just "the window", and a lone
        // × would only reset it to Untitled N+1 anyway. ----
        if self.docs.len() > 1 {
            egui::TopBottomPanel::top("docs").show(ctx, |ui| {
                ui.horizontal(|ui| {
                    // clicks are applied AFTER the loop: mutating `docs`
                    // mid-iteration (close_doc removes an entry) would
                    // leave the fixed range visiting dead indices
                    let mut switch = None;
                    let mut close = None;
                    let mut new = false;
                    for i in 0..self.docs.len() {
                        let title = self.doc_title(i);
                        let label = if self.doc_dirty(i) {
                            format!("{title} *")
                        } else {
                            title
                        };
                        let r = ui.selectable_label(i == self.active_doc, label);
                        if r.clicked() {
                            switch = Some(i);
                        }
                        r.context_menu(|ui| {
                            if ui.button("Close").clicked() {
                                close = Some(i);
                                ui.close_menu();
                            }
                        });
                    }
                    if ui.button("+").on_hover_text("New document").clicked() {
                        new = true;
                    }
                    // one × at the right edge closes the ACTIVE doc —
                    // per-tab icons crowded the strip and suggested any
                    // doc could be closed by clicking next to its name
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(egui::Button::new("×").frame(false))
                            .on_hover_text("Close document")
                            .clicked()
                        {
                            close = Some(self.active_doc);
                        }
                    });
                    if let Some(i) = switch {
                        self.switch_doc(i);
                    }
                    if let Some(i) = close {
                        self.close_doc(i);
                    }
                    if new {
                        self.new_doc();
                    }
                });
            });
        }

        // ---- formula bar ----
        egui::TopBottomPanel::top("bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.monospace(if self.is_range() {
                    format!("{}:{}", self.sel_anchor, self.selected)
                } else {
                    self.selected.to_string()
                });
                ui.label("fx");
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.bar_buf)
                        .desired_width(f32::INFINITY)
                        .font(egui::TextStyle::Monospace),
                );
                // ref boxes below read the bar's buffer while it's edited
                self.bar_focus = resp.has_focus();
                // F4 cycles $ anchors on the ref under the caret (Excel)
                if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::F4)) {
                    f4_cycle(&mut self.bar_buf, resp.id, ui.ctx());
                }
                if !self.busy && resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
                {
                    let sel = self.selected;
                    let buf = self.bar_buf.clone();
                    self.run_job(
                        ctx.clone(),
                        "Recalculating…",
                        move |mut sheet, mut undo, _cancel| {
                            let changed = undo.record(&mut sheet, &sel, &buf);
                            JobDone {
                                sheet: Some(sheet),
                                undo: Some(undo),
                                status: "Ready".into(),
                                file_path: None,
                                dirty: changed.then_some(true),
                                col_w: None,
                                widths: None,
                                book: None,
                            }
                        },
                    );
                }
                if resp.changed() {
                    self.editing = false;
                }
            });
        });

        self.find_bar(ctx);

        // ---- sheet tabs ----
        egui::TopBottomPanel::bottom("tabs").show(ctx, |ui| {
            ui.horizontal(|ui| {
                for i in 0..self.tabs.len() {
                    // inline rename editor replaces the tab label
                    if self.rename_idx == Some(i) {
                        let re = ui.add(
                            egui::TextEdit::singleline(&mut self.rename_buf).desired_width(80.0),
                        );
                        if re.lost_focus() || ui.input(|inp| inp.key_pressed(egui::Key::Enter)) {
                            let name = self.rename_buf.clone();
                            self.rename_idx = None;
                            self.commit_rename(i, name);
                        } else {
                            re.request_focus();
                        }
                        continue;
                    }
                    let name = self.tabs[i].name.clone();
                    let r = ui.selectable_label(i == self.active_tab, &name);
                    if r.clicked() {
                        self.switch_tab(ctx, i);
                    }
                    if r.double_clicked() {
                        self.rename_idx = Some(i);
                        self.rename_buf = name.clone();
                    }
                    r.context_menu(|ui| {
                        if ui.button("Rename").clicked() {
                            self.rename_idx = Some(i);
                            self.rename_buf = name.clone();
                            ui.close_menu();
                        }
                        if self.tabs.len() > 1 && ui.button("Delete").clicked() {
                            self.delete_tab(ctx, i);
                            ui.close_menu();
                        }
                    });
                }
                if ui.button("+").on_hover_text("New sheet").clicked() {
                    self.add_tab(ctx);
                }
            });
        });

        // ---- status ----
        self.refresh_stats();
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.monospace({
                    let prefix = format!("{}!", self.tabs[self.active_tab].name);
                    if self.is_range() {
                        format!("{}{}:{}", prefix, self.sel_anchor, self.selected)
                    } else {
                        format!("{}{}", prefix, self.selected)
                    }
                });
                ui.separator();
                let v = self.sheet.value(&self.selected);
                ui.label(match v {
                    Value::Empty => String::new(),
                    _ => v.display_fmt(self.sheet.style(&self.selected).as_ref()),
                });
                ui.separator();
                if self.busy {
                    ui.add(egui::Spinner::new().size(14.0));
                }
                ui.label(&self.status);
                // Excel-style selection stats pinned right: shown when
                // the selection holds >=1 non-empty cell (a single cell
                // too); text-only selections show Count alone, Sum/Avg
                // appear only with numbers/dates
                let st = self.stats;
                if st.count > 0 {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if st.nums > 0 {
                            ui.monospace(format!("Sum: {}", rustsheet::model::fmt_num(st.sum)));
                            ui.separator();
                        }
                        ui.monospace(format!("Count: {}", st.count));
                        if st.nums > 0 {
                            ui.separator();
                            ui.monospace(format!("Avg: {}", rustsheet::model::fmt_num(st.avg())));
                        }
                    });
                }
            });
        });

        // ---- grid ----
        egui::CentralPanel::default().show(ctx, |ui| {
            if let Some(mut resize) = self.resize_row {
                if resize.committed {
                    if !self.busy {
                        self.resize_row = None;
                    }
                } else if self.busy || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.resize_row = None;
                    self.suppress_click = true;
                } else if ui.input(|i| i.pointer.primary_down()) {
                    if let Some(p) = ui.input(|i| i.pointer.latest_pos()) {
                        resize.height = (resize.original + p.y - resize.origin_y)
                            .clamp(16.0, rustsheet::model::MAX_ROW_H_PX);
                        self.resize_row = Some(resize);
                    }
                    ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
                } else {
                    if let Some(p) = ui.input(|i| i.pointer.latest_pos()) {
                        resize.height = (resize.original + p.y - resize.origin_y)
                            .clamp(16.0, rustsheet::model::MAX_ROW_H_PX);
                    }
                    resize.committed = true;
                    self.resize_row = Some(resize);
                    self.suppress_click = true;
                    self.resize_row_height(ctx, resize.row, resize.height);
                }
            }
            let rows = RowLayout::new(&self.sheet, self.resize_row.map(|r| (r.row, r.height)));
            // keyboard nav + edit triggers when grid focused conceptually.
            // wants_keyboard_input gates it: typing in the formula bar or a
            // color-popup RGB field must not reach the grid.
            if !self.busy
                && !self.editing
                && self.sort_dialog.is_none()
                && self.resize_row.is_none()
                && !ctx.wants_keyboard_input()
            {
                let shift_held = ui.input(|i| i.modifiers.shift);
                if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                    if shift_held {
                        self.extend_sel(self.selected.col, self.selected.row + 1);
                    } else {
                        self.select(self.selected.col, self.selected.row + 1);
                    }
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) && self.selected.row > 0 {
                    if shift_held {
                        self.extend_sel(self.selected.col, self.selected.row - 1);
                    } else {
                        self.select(self.selected.col, self.selected.row - 1);
                    }
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                    if shift_held {
                        self.extend_sel(self.selected.col + 1, self.selected.row);
                    } else {
                        self.select(self.selected.col + 1, self.selected.row);
                    }
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft)) && self.selected.col > 0 {
                    if shift_held {
                        self.extend_sel(self.selected.col - 1, self.selected.row);
                    } else {
                        self.select(self.selected.col - 1, self.selected.row);
                    }
                }
                if ui.input(|i| i.key_pressed(egui::Key::F2)) {
                    self.start_edit(None);
                }
                if ui.input(|i| i.key_pressed(egui::Key::Delete)) {
                    self.delete_sel(ctx);
                }
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    self.select(self.selected.col, self.selected.row + 1);
                }
                // copy/cut: clipboard holds the raw text (formulas preserved).
                // Check both the key event AND egui's Copy/Cut events — a
                // focused widget (e.g. the formula bar) can consume the key
                // before this block sees it, but egui still delivers the events.
                let mut do_copy = ctrl && ui.input(|i| i.key_pressed(egui::Key::C));
                let mut do_cut = ctrl && ui.input(|i| i.key_pressed(egui::Key::X));
                ui.input(|i| {
                    for e in &i.events {
                        match e {
                            egui::Event::Copy => do_copy = true,
                            egui::Event::Cut => do_cut = true,
                            _ => {}
                        }
                    }
                });
                if do_copy {
                    let text = self.sel_tsv();
                    self.clip = Some(Clip {
                        range: self.sel_range(),
                        text: text.clone(),
                        styles: self.sel_styles(),
                        cut: false,
                    });
                    ctx.copy_text(text);
                    self.status = "Copied".into();
                }
                if do_cut {
                    let text = self.sel_tsv();
                    self.clip = Some(Clip {
                        range: self.sel_range(),
                        text: text.clone(),
                        styles: self.sel_styles(),
                        cut: true,
                    });
                    ctx.copy_text(text);
                    self.status = "Cut".into();
                }
                // paste: egui emits Event::Paste on Ctrl+V; the payload may be a
                // TSV block (Excel) — write each field as a cell at row+dr/col+dc
                let mut pasted: Option<String> = None;
                ui.input(|i| {
                    for e in &i.events {
                        if let egui::Event::Paste(t) = e {
                            pasted = Some(t.clone());
                        }
                    }
                });
                if let Some(text) = pasted {
                    // huge TSV blocks go through the same guard — the
                    // field count is what the worker would write
                    let cells: u64 = text
                        .trim_end_matches('\n')
                        .split('\n')
                        .map(|l| l.split('\t').count() as u64)
                        .sum();
                    if cells > HUGE_SEL {
                        self.pending_big = Some(BigOp::Paste(text));
                    } else {
                        self.paste_block(ctx, text, None);
                    }
                }
                // Home / End / PageUp / PageDown (+Ctrl variants);
                // Shift extends the selection instead of collapsing it
                let page = (self.area.height() - HEADER_H).max(1.0);
                let go = |app: &mut Self, col: u32, row: u32| {
                    if ui.input(|i| i.modifiers.shift) {
                        app.extend_sel(col, row);
                    } else {
                        app.select(col, row);
                    }
                };
                if ui.input(|i| i.key_pressed(egui::Key::Home)) {
                    let row = if ctrl { 0 } else { self.selected.row };
                    go(self, 0, row);
                }
                if ui.input(|i| i.key_pressed(egui::Key::End)) {
                    let row = if ctrl {
                        self.sheet.max_row()
                    } else {
                        self.selected.row
                    };
                    go(self, self.sheet.max_col(), row);
                }
                if ui.input(|i| i.key_pressed(egui::Key::PageDown)) {
                    let row = if ctrl {
                        VISIBLE_ROWS - 1
                    } else {
                        rows.row_at(rows.top(self.selected.row) + page)
                            .max(self.selected.row.saturating_add(1))
                            .min(VISIBLE_ROWS - 1)
                    };
                    go(self, self.selected.col, row);
                }
                if ui.input(|i| i.key_pressed(egui::Key::PageUp)) {
                    let row = if ctrl {
                        0
                    } else {
                        rows.row_at(rows.top(self.selected.row) - page)
                            .min(self.selected.row.saturating_sub(1))
                    };
                    go(self, self.selected.col, row);
                }
                // Ctrl+A: select the used range like Excel's first press;
                // last_sel pinned so the view doesn't jump to the far
                // corner — the focused cell stays where it is
                if ctrl && ui.input(|i| i.key_pressed(egui::Key::A)) {
                    self.sel_anchor = CellRef { col: 0, row: 0 };
                    self.extend_sel(self.sheet.max_col(), self.sheet.max_row());
                    self.last_sel = self.selected;
                }
                // typing starts overwrite
                for ev in &ui.input(|i| i.events.clone()) {
                    if let egui::Event::Text(t) = ev {
                        if !t.chars().any(|c| c.is_control()) {
                            self.start_edit(Some(t.clone()));
                        }
                    }
                }
            }

            let grid_id = ui.id().with("grid");
            let ncols = VISIBLE_COLS as usize;
            // prefix sums: x of each column's left edge (content coords)
            let mut col_x = Vec::with_capacity(ncols + 1);
            col_x.push(HEADER_W);
            for c in 0..ncols {
                col_x.push(col_x[c] + self.col_widths[c]);
            }
            let content_w = *col_x.last().unwrap();
            let content_h = HEADER_H + rows.top(VISIBLE_ROWS);

            // grid occupies all remaining space; scrollbars get reserved
            // strips on the right and bottom — cells never paint under them
            let area = ui.available_rect_before_wrap();
            let grid = egui::Rect::from_min_max(area.min, area.max - egui::vec2(SB_W, SB_W));
            self.area = grid;
            let (resp, mut painter) =
                ui.allocate_painter(area.size(), egui::Sense::click_and_drag());
            painter.set_clip_rect(grid);

            // --- scroll ---
            // grid fills the window; consume the wheel wherever the cursor
            // is — unless it sits on a popup/menu layer (e.g. the open font
            // dropdown), which owns the wheel itself
            let wheel_ok = ctx
                .input(|i| i.pointer.interact_pos())
                .and_then(|p| ctx.layer_id_at(p))
                .map(|l| matches!(l.order, egui::Order::Background | egui::Order::Middle))
                .unwrap_or(true);
            if wheel_ok {
                let d = ui.input(|i| i.raw_scroll_delta);
                self.scroll -= d;
            }
            let max_x = (content_w - grid.width()).max(0.0);
            let max_y = (content_h - grid.height()).max(0.0);
            self.scroll.x = self.scroll.x.clamp(0.0, max_x);
            self.scroll.y = self.scroll.y.clamp(0.0, max_y);
            // keep selection visible — ONLY when it changed (keyboard nav).
            // Running this every frame would yank scroll back to the selection
            // and make wheel/thumb scrolling impossible.
            if self.selected != self.last_sel || self.reveal_selection {
                self.reveal_selection = false;
                self.last_sel = self.selected;
                let sel_w = self.col_widths[self.selected.col as usize];
                let sel_x0 = col_x[self.selected.col as usize];
                let sel_x1 = sel_x0 + sel_w;
                let vis_x0 = self.scroll.x + HEADER_W;
                let vis_x1 = self.scroll.x + grid.width();
                if sel_x0 < vis_x0 {
                    self.scroll.x -= vis_x0 - sel_x0;
                } else if sel_x1 > vis_x1 {
                    self.scroll.x += sel_x1 - vis_x1;
                }
                let sel_y0 = HEADER_H + rows.top(self.selected.row);
                let sel_y1 = HEADER_H + rows.top(self.selected.row + 1);
                let vis_y0 = self.scroll.y + HEADER_H;
                let vis_y1 = self.scroll.y + grid.height();
                if sel_y0 < vis_y0 || sel_y1 - sel_y0 > grid.height() - HEADER_H {
                    self.scroll.y = (sel_y0 - HEADER_H).max(0.0);
                } else if sel_y1 > vis_y1 {
                    self.scroll.y += sel_y1 - vis_y1;
                }
            }
            // --- scrollbar drag & track clicks ---
            // classic bars live in the reserved strips outside `grid`
            let vtrack = egui::Rect::from_min_max(
                egui::pos2(grid.right(), area.top()),
                egui::pos2(area.right(), grid.bottom()),
            );
            // the h-track begins after the row headers — a thumb drawn
            // inside the header strip shows up as a stray blob
            let htrack = egui::Rect::from_min_max(
                egui::pos2(area.left() + HEADER_W, grid.bottom()),
                egui::pos2(grid.right(), area.bottom()),
            );
            let vthumb = if max_y > 0.0 {
                let h =
                    (vtrack.height() * vtrack.height() / content_h).clamp(12.0, vtrack.height());
                let y = vtrack.top() + self.scroll.y / max_y * (vtrack.height() - h);
                egui::Rect::from_min_size(egui::pos2(vtrack.left(), y), egui::vec2(SB_W, h))
            } else {
                egui::Rect::NOTHING
            };
            let hthumb = if max_x > 0.0 {
                let w = (htrack.width() * htrack.width() / content_w).clamp(12.0, htrack.width());
                let x = htrack.left() + self.scroll.x / max_x * (htrack.width() - w);
                egui::Rect::from_min_size(egui::pos2(x, htrack.top()), egui::vec2(w, SB_W))
            } else {
                egui::Rect::NOTHING
            };
            let pointer_down = ui.input(|i| i.pointer.primary_down());
            let pointer_pos = ui.input(|i| i.pointer.latest_pos());
            if self.sb_drag == 0 {
                // press landed on a thumb -> start dragging it
                if pointer_down {
                    if let Some(p) = ui.input(|i| i.pointer.press_origin()) {
                        if vthumb.contains(p) {
                            self.sb_drag = 1;
                            self.sb_grab = p.y - vthumb.top();
                        } else if hthumb.contains(p) {
                            self.sb_drag = 2;
                            self.sb_grab = p.x - hthumb.left();
                        }
                    }
                }
            }
            if self.sb_drag != 0 {
                if pointer_down {
                    if let Some(p) = pointer_pos {
                        if self.sb_drag == 1 {
                            let travel = vtrack.height() - vthumb.height();
                            if travel > 0.0 {
                                self.scroll.y =
                                    max_y * (p.y - self.sb_grab - vtrack.top()) / travel;
                            }
                        } else {
                            let travel = htrack.width() - hthumb.width();
                            if travel > 0.0 {
                                self.scroll.x =
                                    max_x * (p.x - self.sb_grab - htrack.left()) / travel;
                            }
                        }
                    }
                } else {
                    self.sb_drag = 0;
                }
            }
            // click on the track (not the thumb) pages up/down
            if resp.clicked() {
                if let Some(p) = resp.interact_pointer_pos() {
                    if max_y > 0.0 && vtrack.contains(p) && !vthumb.contains(p) {
                        let dir = if p.y < vthumb.top() { -1.0 } else { 1.0 };
                        self.scroll.y += dir * vtrack.height();
                    }
                    if max_x > 0.0 && htrack.contains(p) && !hthumb.contains(p) {
                        let dir = if p.x < hthumb.left() { -1.0 } else { 1.0 };
                        self.scroll.x += dir * htrack.width();
                    }
                }
            }
            self.scroll.x = self.scroll.x.clamp(0.0, max_x);
            self.scroll.y = self.scroll.y.clamp(0.0, max_y);
            let off = self.scroll;
            let to_screen =
                |x: f32, y: f32| egui::pos2(area.left() + x - off.x, area.top() + y - off.y);

            // --- column resize drag state ---
            // use the press origin, not the current pointer: by the time
            // the drag threshold is crossed the pointer has already moved
            // away from the boundary it grabbed
            if resp.drag_started() && !self.busy {
                if let Some(p) = ui
                    .input(|i| i.pointer.press_origin())
                    .filter(|p| grid.contains(*p))
                {
                    // screen-space ly for the fixed header region;
                    // content-space (with scroll) only for the row index
                    let ly = p.y - area.top();
                    let lx = p.x - area.left() + off.x;
                    if p.y < area.top() + HEADER_H && p.x > area.left() + HEADER_W {
                        // only an actual boundary drag resizes — a drag
                        // starting mid-header selects the column instead
                        let edge = (0..ncols).find(|&c| (col_x[c + 1] - lx).abs() < 4.0);
                        if let Some(c) = edge {
                            self.resize_col = Some((c, self.col_widths[c]));
                        } else if let Some(c) = (0..ncols).find(|&c| lx < col_x[c + 1]) {
                            if self.editing {
                                self.commit(ctx);
                            }
                            self.hdr_drag = 1;
                            self.sel_anchor = CellRef {
                                col: c as u32,
                                row: VISIBLE_ROWS - 1,
                            };
                            self.extend_sel(c as u32, 0);
                            self.last_sel = self.selected;
                        }
                    } else if p.x <= area.left() + HEADER_W && p.y > area.top() + HEADER_H {
                        let y = ly - HEADER_H + off.y;
                        if let Some(row) = rows.bottom_edge(y) {
                            if !self.busy && !self.editing && !self.bar_focus {
                                let height = self.sheet.row_height(row);
                                self.resize_row = Some(RowResize {
                                    row,
                                    original: height,
                                    height,
                                    origin_y: p.y,
                                    committed: false,
                                });
                                ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
                            }
                        } else {
                            let r = rows.row_at(y);
                            if self.editing {
                                self.commit(ctx);
                            }
                            self.hdr_drag = 2;
                            self.sel_anchor = CellRef {
                                col: VISIBLE_COLS - 1,
                                row: r,
                            };
                            self.extend_sel(0, r);
                            self.last_sel = self.selected;
                        }
                    }
                }
            }
            // dragging across headers extends the row/column range —
            // release ends it, suppressing the trailing click
            if self.hdr_drag != 0 {
                if pointer_down {
                    if let Some(p) = pointer_pos {
                        let lx = p.x - area.left() + off.x;
                        let ly = p.y - area.top() + off.y;
                        if self.hdr_drag == 1 {
                            if let Some(c) = (0..ncols).find(|&c| lx < col_x[c + 1]) {
                                self.extend_sel(c as u32, 0);
                            }
                        } else {
                            let r = rows.row_at(ly - HEADER_H);
                            self.extend_sel(0, r);
                        }
                    }
                } else {
                    self.hdr_drag = 0;
                    self.suppress_click = true;
                }
            }
            if let Some((c, w0)) = self.resize_col {
                if resp.dragged() {
                    let dx = ui.input(|i| i.pointer.delta().x);
                    self.col_widths[c] = (self.col_widths[c] + dx).clamp(30.0, 400.0);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                } else {
                    // one undo record per drag, not per pointer delta
                    if self.undo.record_width(c, w0, self.col_widths[c]) {
                        self.dirty = true;
                    }
                    self.resize_col = None;
                }
            }
            // --- fill handle drag: press inside the selected cell's
            // bottom-right square, drag to a target, release to fill ---
            let sel_cell_rect = {
                let sc = self.selected.col as usize;
                if sc < ncols {
                    egui::Rect::from_min_max(
                        to_screen(col_x[sc], HEADER_H + rows.top(self.selected.row)),
                        to_screen(col_x[sc + 1], HEADER_H + rows.top(self.selected.row + 1)),
                    )
                } else {
                    egui::Rect::NOTHING
                }
            };
            let handle_rect = if sel_cell_rect.is_finite() && !self.editing {
                egui::Rect::from_center_size(
                    sel_cell_rect.right_bottom() - egui::vec2(2.0, 2.0),
                    egui::vec2(10.0, 10.0),
                )
            } else {
                egui::Rect::NOTHING
            };
            if resp.drag_started() && self.fill_drag.is_none() && self.resize_row.is_none() {
                if let Some(p) = ui.input(|i| i.pointer.press_origin()) {
                    if handle_rect.contains(p) {
                        self.fill_drag = Some((self.selected, self.selected));
                    }
                }
            }
            if let Some((anchor, _)) = self.fill_drag {
                if pointer_down {
                    if let Some(p) = pointer_pos {
                        let lx = p.x - area.left() + off.x;
                        let ly = p.y - area.top() + off.y;
                        if p.x > area.left() + HEADER_W && p.y > area.top() + HEADER_H {
                            let c = (0..ncols)
                                .find(|&c| lx < col_x[c + 1])
                                .unwrap_or(anchor.col as usize)
                                as u32;
                            let r = rows.row_at(ly - HEADER_H);
                            self.fill_drag = Some((anchor, CellRef { col: c, row: r }));
                        }
                    }
                    // preview outline over the would-be fill range
                    if let Some((a, t)) = self.fill_drag {
                        let (c0, c1) = (a.col.min(t.col), a.col.max(t.col));
                        let (r0, r1) = (a.row.min(t.row), a.row.max(t.row));
                        if (c0 as usize) < ncols && (c1 as usize) < ncols {
                            let prev = egui::Rect::from_min_max(
                                to_screen(col_x[c0 as usize], HEADER_H + rows.top(r0)),
                                to_screen(col_x[c1 as usize + 1], HEADER_H + rows.top(r1 + 1)),
                            );
                            painter.rect_stroke(
                                prev,
                                0.0,
                                egui::Stroke::new(1.5, egui::Color32::from_rgb(33, 115, 70)),
                                egui::StrokeKind::Inside,
                            );
                        }
                    }
                } else {
                    if let Some((a, t)) = self.fill_drag.take() {
                        if t != a {
                            self.autofill(ctx, a, t);
                        }
                    }
                }
            }
            // --- cell-area drag = range selection (fill handle and the
            // scrollbars take precedence — checked before this runs) ---
            if resp.drag_started() && self.fill_drag.is_none() && !self.sel_drag {
                if let Some(p) = ui.input(|i| i.pointer.press_origin()) {
                    let lx = p.x - area.left() + off.x;
                    let ly = p.y - area.top() + off.y;
                    if p.x > area.left() + HEADER_W
                        && p.y > area.top() + HEADER_H
                        && self.resize_col.is_none()
                        && self.resize_row.is_none()
                        && !vtrack.contains(p)
                        && !htrack.contains(p)
                    {
                        if let Some(c) = (0..ncols).find(|&c| lx < col_x[c + 1]) {
                            let cell = CellRef {
                                col: c as u32,
                                row: rows.row_at(ly - HEADER_H),
                            };
                            if self.editing {
                                self.commit(ctx);
                            }
                            self.sel_drag = true;
                            self.select(cell.col, cell.row);
                        }
                    }
                }
            }
            if self.sel_drag {
                if pointer_down {
                    if let Some(p) = pointer_pos {
                        let lx = p.x - area.left() + off.x;
                        let ly = p.y - area.top() + off.y;
                        if p.x > area.left() + HEADER_W && p.y > area.top() + HEADER_H {
                            if let Some(c) = (0..ncols).find(|&c| lx < col_x[c + 1]) {
                                self.extend_sel(c as u32, rows.row_at(ly - HEADER_H));
                            }
                        }
                    }
                } else {
                    self.sel_drag = false;
                    // release also fires clicked() — swallow it so the
                    // range isn't collapsed by the click handler
                    self.suppress_click = true;
                }
            }
            // hover cursor on header edges
            if resp.hovered()
                && self.resize_col.is_none()
                && self.resize_row.is_none()
                && !self.busy
            {
                if let Some(p) = ui.input(|i| i.pointer.hover_pos()) {
                    let ly = p.y - area.top();
                    let lx = p.x - area.left() + off.x;
                    if p.y < area.top() + HEADER_H && p.x > area.left() + HEADER_W {
                        let near_edge = (0..ncols).any(|c| (col_x[c + 1] - lx).abs() < 4.0);
                        if near_edge {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                        }
                    } else if p.x <= area.left() + HEADER_W
                        && p.y > area.top() + HEADER_H
                        && p.y < grid.bottom()
                        && rows.bottom_edge(ly - HEADER_H + off.y).is_some()
                    {
                        ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
                    }
                }
            }

            // --- cells ---
            let cells_band = egui::Rect::from_min_max(
                egui::pos2(area.left() + HEADER_W, area.top() + HEADER_H),
                grid.max,
            );
            let cell_p = painter.with_clip_rect(cells_band);
            let first_col = (0..ncols).find(|&c| col_x[c + 1] > off.x).unwrap_or(0) as u32;
            let last_col = ((0..ncols)
                .find(|&c| col_x[c] >= off.x + grid.width())
                .unwrap_or(ncols)) as u32;
            let visible_rows = rows.visible(off.y, (grid.height() - HEADER_H).max(0.0));
            let first_row = visible_rows.start;
            let last_row = visible_rows.end;
            for row in first_row..last_row {
                for col in first_col..last_col.min(VISIBLE_COLS) {
                    let c = col as usize;
                    let rect = egui::Rect::from_min_size(
                        to_screen(col_x[c], HEADER_H + rows.top(row)),
                        egui::vec2(col_x[c + 1] - col_x[c], rows.height(row)),
                    );
                    let cr = CellRef { col, row };
                    // merge members skip the per-cell path entirely:
                    // covered cells draw nothing (their raws live in
                    // the merge stash) and anchors paint as one box in
                    // the merge pass below — text, fill, selection
                    let is_sel = cr == self.selected;
                    if self.sheet.is_covered(&cr) || self.sheet.merge_span(&cr).is_some() {
                        continue;
                    }

                    if is_sel && self.editing {
                        let er = ui.put(
                            rect,
                            egui::TextEdit::singleline(&mut self.edit_buf)
                                .font(egui::FontId::proportional(CELL_PT * PT2PX))
                                .desired_width(rect.width()),
                        );
                        er.request_focus();
                        // F4 cycles $ anchors on the ref under the caret
                        if er.has_focus() && ui.input(|i| i.key_pressed(egui::Key::F4)) {
                            f4_cycle(&mut self.edit_buf, er.id, ui.ctx());
                        }
                        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            self.commit(ctx);
                            self.select(col, row + 1);
                        } else if ui.input(|i| i.key_pressed(egui::Key::Tab)) {
                            self.commit(ctx);
                            self.select(col + 1, row);
                        } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            self.editing = false;
                        }
                    } else {
                        let val = self.sheet.value(&cr);
                        // resolved style — inherits the cell's row and
                        // column defaults (two hashmap lookups)
                        let style = self.sheet.style(&cr);
                        // styled background fill (behind text + grid lines)
                        if let Some(fill) = style.and_then(|s| s.fill_color) {
                            cell_p.rect_filled(
                                rect,
                                0.0,
                                egui::Color32::from_rgb(fill[0], fill[1], fill[2]),
                            );
                        }
                        // selected-range tint (active cell included)
                        if self.in_sel(cr) {
                            cell_p.rect_filled(
                                rect,
                                0.0,
                                egui::Color32::from_rgb(33, 115, 70).linear_multiply(0.12),
                            );
                        }
                        if !matches!(val, Value::Empty) {
                            let (text, color) = match val {
                                Value::Error(e) => {
                                    (e.clone(), egui::Color32::from_rgb(220, 60, 60))
                                }
                                _ => (val.display_fmt(style.as_ref()), ui.visuals().text_color()),
                            };
                            let color = style
                                .and_then(|s| s.text_color)
                                .map(|c| egui::Color32::from_rgb(c[0], c[1], c[2]))
                                .unwrap_or(color);
                            // alignment: explicit style > type-based default
                            let align = style
                                .and_then(|s| s.align)
                                .map(|a| match a {
                                    rustsheet::model::HAlign::Left => egui::Align2::LEFT_CENTER,
                                    rustsheet::model::HAlign::Center => egui::Align2::CENTER_CENTER,
                                    rustsheet::model::HAlign::Right => egui::Align2::RIGHT_CENTER,
                                })
                                .unwrap_or(if matches!(val, Value::Number(_) | Value::Date(_)) {
                                    egui::Align2::RIGHT_CENTER
                                } else {
                                    egui::Align2::LEFT_CENTER
                                });
                            let pos = match align {
                                egui::Align2::RIGHT_CENTER => {
                                    egui::pos2(rect.right() - 4.0, rect.center().y)
                                }
                                egui::Align2::CENTER_CENTER => rect.center(),
                                _ => egui::pos2(rect.left() + 4.0, rect.center().y),
                            };
                            let (font, faux_bold, faux_ital) = self.cell_font(style.as_ref());
                            // Excel overflow: text spills over empty
                            // neighbors in the alignment's direction
                            // (centered text spills both ways)
                            let mut clip = rect.shrink(2.0);
                            let need_w = ui.ctx().fonts(|f| {
                                f.layout_no_wrap(text.clone(), font.clone(), color).size().x
                            });
                            let spare = need_w - (rect.width() - 8.0);
                            if spare > 0.0 {
                                let empty =
                                    |cc: u32| self.sheet.raw(&CellRef { col: cc, row }).is_empty();
                                if matches!(
                                    align,
                                    egui::Align2::LEFT_CENTER | egui::Align2::CENTER_CENTER
                                ) {
                                    let mut cc = col + 1;
                                    let mut extra = 0.0;
                                    while (cc as usize) < ncols && empty(cc) && extra < spare {
                                        extra += self.col_widths[cc as usize];
                                        cc += 1;
                                    }
                                    clip.max.x += extra;
                                }
                                if matches!(
                                    align,
                                    egui::Align2::RIGHT_CENTER | egui::Align2::CENTER_CENTER
                                ) {
                                    let mut cc = col.checked_sub(1);
                                    let mut extra = 0.0;
                                    while let Some(x) = cc {
                                        if !empty(x) || extra >= spare {
                                            break;
                                        }
                                        extra += self.col_widths[x as usize];
                                        cc = x.checked_sub(1);
                                    }
                                    clip.min.x -= extra;
                                }
                            }
                            let clipped = cell_p.with_clip_rect(clip);
                            if faux_ital {
                                // no italic face — shear the glyphs like
                                // egui's RichText::italics does
                                let galley = ui.ctx().fonts(|f| {
                                    f.layout_job(egui::text::LayoutJob::single_section(
                                        text.clone(),
                                        egui::text::TextFormat {
                                            italics: true,
                                            font_id: font.clone(),
                                            color,
                                            ..Default::default()
                                        },
                                    ))
                                });
                                let grect = align.anchor_size(pos, galley.size());
                                clipped.add(egui::Shape::galley(grect.min, galley, color));
                            } else {
                                clipped.text(pos, align, &text, font.clone(), color);
                            }
                            if faux_bold {
                                // faux-bold: second pass 1px to the right
                                clipped.text(pos + egui::vec2(1.0, 0.0), align, text, font, color);
                            }
                        }
                        if is_sel {
                            cell_p.rect_stroke(
                                rect,
                                0.0,
                                egui::Stroke::new(2.0, egui::Color32::from_rgb(33, 115, 70)),
                                egui::StrokeKind::Inside,
                            );
                            // fill handle: small square at the cell's bottom-right
                            let h = egui::Rect::from_center_size(
                                rect.right_bottom() - egui::vec2(2.0, 2.0),
                                egui::vec2(7.0, 7.0),
                            );
                            cell_p.rect_filled(h, 0.0, egui::Color32::from_rgb(33, 115, 70));
                            cell_p.rect_stroke(
                                h,
                                0.0,
                                egui::Stroke::new(1.0, egui::Color32::WHITE),
                                egui::StrokeKind::Inside,
                            );
                        }
                    }
                }
            }

            // grid lines drawn ONCE as hairlines (per-cell rects would double
            // every shared edge making them look 2px/darker)
            let grid_color = egui::Color32::from_gray(217);
            for row in first_row..=last_row.min(VISIBLE_ROWS) {
                let y = to_screen(0.0, HEADER_H + rows.top(row)).y;
                let a = egui::pos2(area.left() + HEADER_W, y);
                let b = egui::pos2(area.right(), y);
                cell_p.line_segment([a, b], egui::Stroke::new(1.0, grid_color));
            }
            for c in first_col as usize..=last_col.min(VISIBLE_COLS) as usize {
                let x = to_screen(col_x[c], 0.0).x;
                let a = egui::pos2(x, area.top() + HEADER_H);
                let b = egui::pos2(x, area.bottom());
                cell_p.line_segment([a, b], egui::Stroke::new(1.0, grid_color));
            }

            // frame around the selected range (anchor..focus), drawn over
            // the grid lines; the active cell's own stroke stays inside it
            if self.is_range() {
                let (c0, c1, r0, r1) = self.sel_range();
                if (c1 as usize) < ncols {
                    let frame = egui::Rect::from_min_max(
                        to_screen(col_x[c0 as usize], HEADER_H + rows.top(r0)),
                        to_screen(col_x[c1 as usize + 1], HEADER_H + rows.top(r1 + 1)),
                    );
                    cell_p.rect_stroke(
                        frame,
                        0.0,
                        egui::Stroke::new(1.5, egui::Color32::from_rgb(33, 115, 70)),
                        egui::StrokeKind::Inside,
                    );
                }
            }

            // cell borders — a dedicated pass AFTER grid lines and the
            // range frame so styled edges win over both. Each styled
            // edge strokes the cell boundary it owns; on shared edges
            // the later cell simply overdraws (Excel resolves a winner
            // — v1 doesn't need that).
            for row in first_row..last_row {
                for col in first_col..last_col.min(VISIBLE_COLS) {
                    let cr = CellRef { col, row };
                    let Some(b) = self.sheet.style(&cr).and_then(|s| s.borders) else {
                        continue;
                    };
                    let c = col as usize;
                    let x0 = to_screen(col_x[c], 0.0).x;
                    let x1 = to_screen(col_x[c + 1], 0.0).x;
                    let y0 = to_screen(0.0, HEADER_H + rows.top(row)).y;
                    let y1 = to_screen(0.0, HEADER_H + rows.top(row + 1)).y;
                    let edge = |e: Option<BorderEdge>| {
                        e.map(|e| {
                            // None color = near-black default; weights
                            // map to Excel's ~1/2/3px look
                            egui::Stroke::new(
                                match e.weight {
                                    BorderWeight::Thin => 1.0,
                                    BorderWeight::Medium => 2.0,
                                    BorderWeight::Thick => 3.0,
                                },
                                e.color
                                    .map(|c| egui::Color32::from_rgb(c[0], c[1], c[2]))
                                    .unwrap_or(egui::Color32::from_rgb(35, 35, 35)),
                            )
                        })
                    };
                    if let Some(s) = edge(b.top) {
                        cell_p.line_segment([egui::pos2(x0, y0), egui::pos2(x1, y0)], s);
                    }
                    if let Some(s) = edge(b.bottom) {
                        cell_p.line_segment([egui::pos2(x0, y1), egui::pos2(x1, y1)], s);
                    }
                    if let Some(s) = edge(b.left) {
                        cell_p.line_segment([egui::pos2(x0, y0), egui::pos2(x0, y1)], s);
                    }
                    if let Some(s) = edge(b.right) {
                        cell_p.line_segment([egui::pos2(x1, y0), egui::pos2(x1, y1)], s);
                    }
                }
            }

            // merged ranges — drawn LAST so the box blank-out erases
            // interior grid lines, covered cells' borders and any
            // selection-frame edge crossing the merge. The anchor's
            // style then re-draws on the box perimeter. A frame edge
            // that lands mid-merge gets covered — cosmetic, accepted.
            // Collected first: the loop below mutates self (commit /
            // select / edit_buf) and can't hold a sheet borrow.
            let merges: Vec<(CellRef, u32, u32)> = self
                .sheet
                .iter_merges()
                .map(|(a, w, h)| (*a, w, h))
                .collect();
            for (a, mw, mh) in &merges {
                // only draws intersecting the visible window — merges
                // can start off-screen
                if a.row >= last_row
                    || a.row + mh <= first_row
                    || a.col >= last_col.min(VISIBLE_COLS)
                    || a.col + mw <= first_col
                {
                    continue;
                }
                let ac = a.col as usize;
                let bc = ((a.col + mw) as usize).min(ncols);
                if ac >= ncols {
                    continue;
                }
                let mrect = egui::Rect::from_min_max(
                    to_screen(col_x[ac], HEADER_H + rows.top(a.row)),
                    to_screen(col_x[bc], HEADER_H + rows.top(a.row + mh)),
                );
                let style = self.sheet.style(a);
                let bg = style
                    .and_then(|s| s.fill_color)
                    .map(|f| egui::Color32::from_rgb(f[0], f[1], f[2]))
                    .unwrap_or(egui::Color32::WHITE);
                cell_p.rect_filled(mrect, 0.0, bg);
                // tint the whole box when any of it is selected
                let (sc0, sc1, sr0, sr1) = self.sel_range();
                if a.col <= sc1 && a.col + mw - 1 >= sc0 && a.row <= sr1 && a.row + mh - 1 >= sr0 {
                    cell_p.rect_filled(
                        mrect,
                        0.0,
                        egui::Color32::from_rgb(33, 115, 70).linear_multiply(0.12),
                    );
                }
                // the anchor's borders wrap the whole merge box
                if let Some(b) = style.and_then(|s| s.borders) {
                    let stroke = |e: Option<BorderEdge>| {
                        e.map(|e| {
                            egui::Stroke::new(
                                match e.weight {
                                    BorderWeight::Thin => 1.0,
                                    BorderWeight::Medium => 2.0,
                                    BorderWeight::Thick => 3.0,
                                },
                                e.color
                                    .map(|c| egui::Color32::from_rgb(c[0], c[1], c[2]))
                                    .unwrap_or(egui::Color32::from_rgb(35, 35, 35)),
                            )
                        })
                    };
                    if let Some(s) = stroke(b.top) {
                        cell_p.line_segment([mrect.left_top(), mrect.right_top()], s);
                    }
                    if let Some(s) = stroke(b.bottom) {
                        cell_p.line_segment([mrect.left_bottom(), mrect.right_bottom()], s);
                    }
                    if let Some(s) = stroke(b.left) {
                        cell_p.line_segment([mrect.left_top(), mrect.left_bottom()], s);
                    }
                    if let Some(s) = stroke(b.right) {
                        cell_p.line_segment([mrect.right_top(), mrect.right_bottom()], s);
                    }
                }
                // active-cell frame + fill handle on the box
                if self.selected == *a {
                    cell_p.rect_stroke(
                        mrect,
                        0.0,
                        egui::Stroke::new(2.0, egui::Color32::from_rgb(33, 115, 70)),
                        egui::StrokeKind::Inside,
                    );
                    let hsq = egui::Rect::from_center_size(
                        mrect.right_bottom() - egui::vec2(2.0, 2.0),
                        egui::vec2(7.0, 7.0),
                    );
                    cell_p.rect_filled(hsq, 0.0, egui::Color32::from_rgb(33, 115, 70));
                    cell_p.rect_stroke(
                        hsq,
                        0.0,
                        egui::Stroke::new(1.0, egui::Color32::WHITE),
                        egui::StrokeKind::Inside,
                    );
                }
                if self.selected == *a && self.editing {
                    // the in-cell editor spans the whole merge
                    let er = ui.put(
                        mrect,
                        egui::TextEdit::singleline(&mut self.edit_buf)
                            .font(egui::FontId::proportional(CELL_PT * PT2PX))
                            .desired_width(mrect.width()),
                    );
                    er.request_focus();
                    if er.has_focus() && ui.input(|i| i.key_pressed(egui::Key::F4)) {
                        f4_cycle(&mut self.edit_buf, er.id, ui.ctx());
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        self.commit(ctx);
                        self.select(a.col, a.row + mh);
                    } else if ui.input(|i| i.key_pressed(egui::Key::Tab)) {
                        self.commit(ctx);
                        self.select(a.col + mw, a.row);
                    } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.editing = false;
                    }
                } else {
                    // Merge & Center: the anchor's value centers over
                    // the box regardless of the stored align style
                    let val = self.sheet.value(a);
                    if !matches!(val, Value::Empty) {
                        let (text, color) = match val {
                            Value::Error(e) => (e.clone(), egui::Color32::from_rgb(220, 60, 60)),
                            _ => (val.display_fmt(style.as_ref()), ui.visuals().text_color()),
                        };
                        let color = style
                            .and_then(|s| s.text_color)
                            .map(|c| egui::Color32::from_rgb(c[0], c[1], c[2]))
                            .unwrap_or(color);
                        let (font, faux_bold, faux_ital) = self.cell_font(style.as_ref());
                        let clipped = cell_p.with_clip_rect(mrect.shrink(2.0));
                        let pos = mrect.center();
                        if faux_ital {
                            let galley = ui.ctx().fonts(|f| {
                                f.layout_job(egui::text::LayoutJob::single_section(
                                    text.clone(),
                                    egui::text::TextFormat {
                                        italics: true,
                                        font_id: font.clone(),
                                        color,
                                        ..Default::default()
                                    },
                                ))
                            });
                            let grect = egui::Align2::CENTER_CENTER.anchor_size(pos, galley.size());
                            clipped.add(egui::Shape::galley(grect.min, galley, color));
                        } else {
                            clipped.text(
                                pos,
                                egui::Align2::CENTER_CENTER,
                                &text,
                                font.clone(),
                                color,
                            );
                        }
                        if faux_bold {
                            clipped.text(
                                pos + egui::vec2(1.0, 0.0),
                                egui::Align2::CENTER_CENTER,
                                text,
                                font,
                                color,
                            );
                        }
                    }
                }
            }

            // Excel-style ref boxes: while a formula is edited (in-cell
            // or via the formula bar) outline each referenced cell and
            // range in a cycling color
            let edit_src = if self.editing {
                Some(self.edit_buf.as_str())
            } else if self.bar_focus {
                Some(self.bar_buf.as_str())
            } else {
                None
            };
            if let Some(src) = edit_src.filter(|s| s.starts_with('=')) {
                if let Ok(ast) = rustsheet::formula::parse_formula(&src[1..]) {
                    let mut spans = Vec::new();
                    ref_spans(&ast, &mut spans);
                    let sheet_name = self.tabs[self.active_tab].name.clone();
                    const REF_COLORS: [egui::Color32; 4] = [
                        egui::Color32::from_rgb(59, 110, 240),
                        egui::Color32::from_rgb(22, 163, 74),
                        egui::Color32::from_rgb(230, 30, 60),
                        egui::Color32::from_rgb(160, 80, 200),
                    ];
                    for (i, (sheet, lo, hi)) in spans.into_iter().enumerate() {
                        // refs to other sheets get no box here
                        if sheet.is_some_and(|s| !s.eq_ignore_ascii_case(&sheet_name)) {
                            continue;
                        }
                        if hi.col as usize >= ncols || hi.row >= VISIBLE_ROWS {
                            continue;
                        }
                        let r = egui::Rect::from_min_max(
                            to_screen(col_x[lo.col as usize], HEADER_H + rows.top(lo.row)),
                            to_screen(col_x[hi.col as usize + 1], HEADER_H + rows.top(hi.row + 1)),
                        );
                        cell_p.rect_stroke(
                            r,
                            0.0,
                            egui::Stroke::new(1.5, REF_COLORS[i % REF_COLORS.len()]),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
            }

            // --- clicks: select / edit ---
            if resp.clicked() {
                if self.suppress_click {
                    self.suppress_click = false;
                } else if let Some(p) = resp.interact_pointer_pos() {
                    let lx = p.x - area.left() + off.x;
                    let ly = p.y - area.top() + off.y;
                    if p.x > area.left() + HEADER_W
                        && p.y > area.top() + HEADER_H
                        && self.resize_col.is_none()
                        && self.resize_row.is_none()
                        && !vtrack.contains(p)
                        && !htrack.contains(p)
                    {
                        let col = (0..ncols).find(|&c| lx < col_x[c + 1]);
                        let row = rows.row_at(ly - HEADER_H);
                        if let Some(c) = col {
                            let col = c as u32;
                            if self.editing {
                                self.commit(ctx);
                            }
                            if ui.input(|i| i.modifiers.shift) {
                                self.extend_sel(col, row);
                            } else if self.selected == (CellRef { col, row }) {
                                self.start_edit(None);
                            } else {
                                self.select(col, row);
                            }
                        }
                    }
                    // header clicks select the whole row / column; the
                    // corner cell selects everything
                    else if p.y > area.top() + HEADER_H
                        && p.x <= area.left() + HEADER_W
                        && !htrack.contains(p)
                    {
                        let row = rows.row_at(ly - HEADER_H);
                        if self.editing {
                            self.commit(ctx);
                        }
                        // anchor at the far end, focus on the visible
                        // end — the far end only exists to define the
                        // range; pinning last_sel stops the jump-scroll
                        self.sel_anchor = CellRef {
                            col: VISIBLE_COLS - 1,
                            row,
                        };
                        self.extend_sel(0, row);
                        self.last_sel = self.selected;
                    } else if p.y <= area.top() + HEADER_H && p.x > area.left() + HEADER_W {
                        if let Some(c) = (0..ncols).find(|&c| lx < col_x[c + 1]) {
                            if self.editing {
                                self.commit(ctx);
                            }
                            self.sel_anchor = CellRef {
                                col: c as u32,
                                row: VISIBLE_ROWS - 1,
                            };
                            self.extend_sel(c as u32, 0);
                            self.last_sel = self.selected;
                        }
                    } else if p.y <= area.top() + HEADER_H && p.x <= area.left() + HEADER_W {
                        if self.editing {
                            self.commit(ctx);
                        }
                        self.sel_anchor = CellRef {
                            col: VISIBLE_COLS - 1,
                            row: VISIBLE_ROWS - 1,
                        };
                        self.extend_sel(0, 0);
                        self.last_sel = self.selected;
                    }
                }
            }
            // right-click a header → remember which line; a plain Area
            // popup below (egui's context_menu sizes oddly here and
            // interact_pos moves once the menu opens)
            if resp.secondary_clicked() {
                if let Some(p) = resp
                    .interact_pointer_pos()
                    .or_else(|| ui.input(|i| i.pointer.press_origin()))
                {
                    let lx = p.x - area.left() + off.x;
                    let ly = p.y - area.top() + off.y;
                    self.grid_menu = if p.y < area.top() + HEADER_H && p.x > area.left() + HEADER_W
                    {
                        (0..ncols)
                            .find(|&c| lx < col_x[c + 1])
                            .map(|c| (p, c as u32, false))
                    } else if p.y > area.top() + HEADER_H && p.x <= area.left() + HEADER_W {
                        let row = rows.row_at(ly - HEADER_H);
                        Some((p, row, true))
                    } else {
                        None
                    };
                }
            }
            if let Some((pos, idx, is_row)) = self.grid_menu {
                let mut open = true;
                let menu = egui::Area::new(egui::Id::new("grid_ctx_menu"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(pos)
                    .show(ctx, |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.set_min_width(150.0);
                            use rustsheet::formula::GridOp as G;
                            if is_row {
                                if ui.button("Insert row above").clicked() {
                                    self.grid_op(ctx, G::InsertRow(idx), "Inserting row…");
                                    open = false;
                                }
                                if ui.button("Delete row").clicked() {
                                    self.grid_op(ctx, G::DeleteRow(idx), "Deleting row…");
                                    open = false;
                                }
                            } else {
                                if ui.button("Insert column left").clicked() {
                                    self.grid_op(ctx, G::InsertCol(idx), "Inserting column…");
                                    open = false;
                                }
                                if ui.button("Delete column").clicked() {
                                    self.grid_op(ctx, G::DeleteCol(idx), "Deleting column…");
                                    open = false;
                                }
                            }
                        });
                    });
                let menu_rect = menu.response.rect;
                if ctx.input(|i| i.pointer.any_pressed()) {
                    if let Some(p) = ctx.input(|i| i.pointer.interact_pos()) {
                        if !menu_rect.contains(p) {
                            open = false;
                        }
                    }
                }
                if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    open = false;
                }
                if !open {
                    self.grid_menu = None;
                }
            }
            if resp.double_clicked() {
                if let Some(p) = resp.interact_pointer_pos() {
                    let lx = p.x - area.left() + off.x;
                    let sly = p.y - area.top();
                    if p.y < area.top() + HEADER_H {
                        // double-click a column boundary in the header -> auto-fit
                        if p.x > area.left() + HEADER_W {
                            if let Some(c) = (0..ncols).find(|&c| (col_x[c + 1] - lx).abs() < 4.0) {
                                self.autofit_col(ctx, c);
                            }
                        }
                    } else {
                        let ly = sly + off.y;
                        if p.x > area.left() + HEADER_W && p.y > area.top() + HEADER_H {
                            let col = (0..ncols).find(|&c| lx < col_x[c + 1]);
                            let row = rows.row_at(ly - HEADER_H);
                            if let Some(c) = col {
                                self.select(c as u32, row);
                                self.start_edit(None);
                            }
                        }
                    }
                }
            }

            // --- headers overlay (drawn last, opaque) ---
            let hdr_bg = egui::Color32::from_gray(242);
            let sel_hdr_bg = egui::Color32::from_rgb(255, 235, 156);
            let hdr_fg = egui::Color32::from_gray(60);
            let hdr_line = egui::Stroke::new(1.0, egui::Color32::from_gray(190));

            // column headers
            for c in 0..ncols {
                let w = col_x[c + 1] - col_x[c];
                let x = area.left() + col_x[c] - off.x;
                if x + w < area.left() + HEADER_W || x > grid.right() {
                    continue;
                }
                let r =
                    egui::Rect::from_min_size(egui::pos2(x, area.top()), egui::vec2(w, HEADER_H));
                painter.rect_filled(
                    r,
                    0.0,
                    if c as u32 == self.selected.col {
                        sel_hdr_bg
                    } else {
                        hdr_bg
                    },
                );
                painter.with_clip_rect(r).text(
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    CellRef::col_name(c as u32),
                    self.header_font(),
                    hdr_fg,
                );
                painter.rect_stroke(r, 0.0, hdr_line, egui::StrokeKind::Inside);
            }

            // row headers
            let row_p = painter.with_clip_rect(egui::Rect::from_min_max(
                egui::pos2(area.left(), area.top() + HEADER_H),
                egui::pos2(area.left() + HEADER_W, grid.bottom()),
            ));
            for row in first_row..last_row {
                let y = area.top() + HEADER_H + rows.top(row) - off.y;
                let r = egui::Rect::from_min_size(
                    egui::pos2(area.left(), y),
                    egui::vec2(HEADER_W, rows.height(row)),
                );
                row_p.rect_filled(
                    r,
                    0.0,
                    if row == self.selected.row {
                        sel_hdr_bg
                    } else {
                        hdr_bg
                    },
                );
                row_p.with_clip_rect(r).text(
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("{}", row + 1),
                    self.header_font(),
                    hdr_fg,
                );
                row_p.rect_stroke(r, 0.0, hdr_line, egui::StrokeKind::Inside);
            }

            // corner box
            painter.rect_filled(
                egui::Rect::from_min_size(area.min, egui::vec2(HEADER_W, HEADER_H)),
                0.0,
                egui::Color32::from_gray(140),
            );

            // --- classic scrollbars: light track + darker thumb + corner ---
            painter.set_clip_rect(area);
            let track_col = egui::Color32::from_gray(240);
            let thumb_col = egui::Color32::from_gray(192);
            painter.rect_filled(vtrack, 0.0, track_col);
            painter.rect_filled(htrack, 0.0, track_col);
            painter.rect_filled(egui::Rect::from_min_max(grid.max, area.max), 0.0, track_col);
            if max_y > 0.0 {
                painter.rect_filled(vthumb, 4.0, thumb_col);
            }
            if max_x > 0.0 {
                painter.rect_filled(hthumb, 4.0, thumb_col);
            }
            let _ = grid_id;
        });

        self.show_sort_dialog(ctx);

        // ---- help / about modal ----
        if self.show_help {
            ctx.memory_mut(|m| m.close_popup());
            let mut open = true;
            egui::Window::new("About RustSheet")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.heading("RustSheet");
                        ui.monospace(format!(
                            "v{} · {} build",
                            env!("CARGO_PKG_VERSION"),
                            if cfg!(debug_assertions) {
                                "debug"
                            } else {
                                "release"
                            }
                        ));
                    });
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("Recent changes").strong());
                    for line in [
                        "Column/row formatting: click a header (or",
                        "select all) and apply font, fill, borders or",
                        "number format — one style record per line,",
                        "no per-cell flood, and cells typed later",
                        "inherit. Round-trips via xlsx <col style>",
                        "Toolbar icons moved to the Phosphor font —",
                        "crisp at any DPI, follows light/dark theme",
                    ] {
                        ui.label(format!("• {line}"));
                    }
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("Main features").strong());
                    for line in [
                        "Virtualized 1M-row × 702-col grid, Excel-style theme",
                        "Formulas: refs, ranges, SUM/AVG/AVERAGE/MIN/MAX, comparisons",
                        "Cell styles: bold/italic, fonts, colors, alignment",
                        "Range select, fill handle, copy/cut/paste (TSV)",
                        "XLSX & CSV load/save, computed-CSV export",
                        "Undo/redo, background workers, dirty tracking",
                    ] {
                        ui.label(format!("• {line}"));
                    }
                });
            if !open {
                self.show_help = false;
            }
        }

        // ---- working overlay: appears only once a job outlives a
        // short delay so quick commits don't flash it; Cancel sets the
        // flag the worker's loops poll
        if self.busy {
            // no worker events arrive mid-job — keep repainting or the
            // overlay could never show up
            ctx.request_repaint_after(Duration::from_millis(150));
            if self
                .job_started
                .is_some_and(|t| t.elapsed() > Duration::from_millis(300))
            {
                egui::Area::new(egui::Id::new("working"))
                    .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                    .show(ctx, |ui| {
                        egui::Frame::window(&ctx.style()).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.add(egui::Spinner::new().size(14.0));
                                ui.label(&self.status);
                                if ui.button("Cancel").clicked() {
                                    // detach + flag: the result is
                                    // discarded even if the worker's
                                    // loop can't bail out mid-way
                                    // (file loads never poll the flag)
                                    self.detach_job();
                                    self.status = "Cancelled".into();
                                }
                            });
                        });
                    });
            }
        }

        // ---- huge-selection guard: style/delete/fill/paste/sort over
        // >1M cells asks before materializing that many edits
        if self.pending_big.is_some() {
            let n = self.sel_cell_count();
            let can_clamp = self.used_sel_range().is_some();
            let mut answer: Option<Option<bool>> = None; // Some(true)=used only, Some(false)=continue, None=cancel
            egui::Window::new("Large selection")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label(format!("This affects {n} cells."));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(can_clamp, egui::Button::new("Used range only"))
                            .on_hover_text("Apply only to the range that contains data")
                            .clicked()
                        {
                            answer = Some(Some(true));
                        }
                        if ui.button("Continue anyway").clicked() {
                            answer = Some(Some(false));
                        }
                        if ui.button("Cancel").clicked() {
                            answer = Some(None);
                        }
                    });
                });
            match answer {
                Some(Some(used_only)) => self.finish_big(ctx, used_only),
                Some(None) => self.pending_big = None,
                None => {}
            }
        }

        // ---- unsaved changes dialog ----
        if self.confirm.is_some() {
            // popup Areas render above the modal window — close them
            ctx.memory_mut(|m| m.close_popup());
            // name the document the prompt is about — with several docs
            // open "the document" is ambiguous
            let what = match &self.confirm {
                Some(Confirm::CloseDoc(i)) => format!("\"{}\"", self.doc_title(*i)),
                _ => format!("\"{}\"", self.doc_title(self.active_doc)),
            };
            let mut answer: Option<Option<bool>> = None; // Some(true)=save, Some(false)=discard, None=cancel
            egui::Window::new("Unsaved changes")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.label(format!(
                        "{what} has unsaved changes. Save before continuing?"
                    ));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() {
                            answer = Some(Some(true));
                        }
                        if ui.button("Don't save").clicked() {
                            answer = Some(Some(false));
                        }
                        if ui.button("Cancel").clicked() {
                            answer = Some(None);
                        }
                    });
                });
            if let Some(save) = answer {
                match self.confirm.take() {
                    Some(Confirm::Exit) => match save {
                        Some(true) => {
                            if self.save_current() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        }
                        Some(false) => {
                            // Close re-triggers close_requested next frame;
                            // clear dirty so it isn't cancelled again. If a
                            // PARKED doc is still dirty the close handler
                            // switches to it and prompts once more.
                            self.dirty = false;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        None => {}
                    },
                    Some(Confirm::CloseDoc(i)) => match save {
                        Some(true) => {
                            // the user may have switched docs while the
                            // dialog was open — save acts on the live doc
                            if i != self.active_doc {
                                self.switch_doc(i);
                            }
                            if self.save_current() {
                                self.close_doc_now(i);
                            }
                        }
                        Some(false) => {
                            self.close_doc_now(i);
                        }
                        None => {}
                    },
                    None => {}
                }
            }
        }
    }
}

/// Window/taskbar icon drawn as pixels: white grid on a sheet, one cell
/// selected (dark green) — a miniature of the app itself.
fn app_icon() -> egui::IconData {
    const N: usize = 64;
    let mut rgba = vec![0u8; N * N * 4];
    for y in 0..N {
        for x in 0..N {
            let i = (y * N + x) * 4;
            let border = x < 3 || y < 3 || x >= N - 3 || y >= N - 3;
            let line = x % 16 < 2 || y % 16 < 2;
            // selected cell: 2nd column, 2nd row of the 4x4 mini-grid
            let sel = (17..32).contains(&x) && (17..32).contains(&y);
            let c = if border || sel {
                [33u8, 115, 70] // dark green
            } else if line {
                [190u8, 190, 190] // grid line
            } else {
                [255u8, 255, 255] // cell
            };
            rgba[i..i + 3].copy_from_slice(&c);
            rgba[i + 3] = 255;
        }
    }
    egui::IconData {
        rgba,
        width: N as u32,
        height: N as u32,
    }
}

pub fn run() -> eframe::Result<()> {
    // windows-subsystem builds have no console — panics would die
    // silently (only exit code 101). Keep the real message + backtrace.
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let mut p = std::env::temp_dir();
        p.push("rustsheet-panic.log");
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&p)
        {
            use std::io::Write;
            let _ = writeln!(f, "{info}");
            let _ = writeln!(f, "{}", std::backtrace::Backtrace::force_capture());
        }
        prev(info);
    }));
    eframe::run_native(
        "RustSheet",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([1100.0, 700.0])
                .with_min_inner_size([320.0, 240.0])
                .with_icon(app_icon()),
            ..Default::default()
        },
        Box::new(|cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            let (faces, default_face) = load_system_fonts(&cc.egui_ctx);
            let mut app = SheetApp::default();
            app.font_faces = faces;
            app.default_face = default_face;
            app.font_rx = Some(spawn_font_scan(cc.egui_ctx.clone()));
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod find_tests {
    use super::*;

    fn finish_job(app: &mut SheetApp, ctx: &egui::Context) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.busy && std::time::Instant::now() < deadline {
            app.poll_job(ctx);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(!app.busy, "worker did not finish");
    }

    #[test]
    fn row_layout_skips_tall_rows_and_uses_preview_without_mutating_sheet() {
        let mut sheet = Sheet::new();
        sheet.set_row_height(1, 120.0);
        let rows = RowLayout::new(&sheet, None);
        assert_eq!(rows.top(0), 0.0);
        assert_eq!(rows.top(1), ROW_H);
        assert_eq!(rows.top(2), 140.0);
        assert_eq!(rows.row_at(19.9), 0);
        assert_eq!(rows.row_at(20.0), 1);
        assert_eq!(rows.row_at(139.9), 1);
        assert_eq!(rows.row_at(140.0), 2);
        assert_eq!(rows.visible(48.0, 60.0), 1..2);
        assert_eq!(rows.visible(144.0, 24.0), 2..4);
        assert_eq!(rows.visible(136.0, 40.0), 1..4);
        assert_eq!(rows.bottom_edge(138.0), Some(1));
        assert_eq!(rows.bottom_edge(143.0), Some(1));
        assert_eq!(rows.bottom_edge(148.0), None);
        let preview = RowLayout::new(&sheet, Some((1, 200.0)));
        assert_eq!(preview.top(2), 220.0);
        assert_eq!(preview.height(1), 200.0);
        assert_eq!(sheet.row_height(1), 120.0);
        let uniform = RowLayout::new(&Sheet::new(), None);
        assert_eq!(uniform.row_at(2400.0), 120);
        assert_eq!(uniform.visible(48.0, 48.0), 2..5);
        assert_eq!(uniform.row_at(f32::MAX), VISIBLE_ROWS - 1);
    }

    #[test]
    fn row_layout_sparse_prefix_matches_a_cumulative_scan() {
        let mut sheet = Sheet::new();
        for (row, height) in [(1, 120.0), (5, 18.5), (9, 500.0), (99, 40.0)] {
            sheet.set_row_height(row, height);
        }
        let layout = RowLayout::new(&sheet, None);
        let mut top = 0.0;
        for row in 0..200 {
            assert_eq!(layout.top(row), top);
            assert_eq!(layout.row_at(top + sheet.row_height(row) / 2.0), row);
            top += sheet.row_height(row);
        }
        assert_eq!(layout.overrides.len(), 4);
        let distant = 900_000;
        assert_eq!(layout.row_at(layout.top(distant) + 8.0), distant);
    }

    #[test]
    fn resize_row_worker_is_one_undo_step_and_survives_tab_switches() {
        let ctx = egui::Context::default();
        let mut app = SheetApp::default();
        app.resize_row_height(&ctx, 7, 88.5);
        finish_job(&mut app, &ctx);
        assert!(app.dirty);
        assert_eq!(app.sheet.row_height(7), 88.5);
        assert_eq!(app.undo.undo_desc().as_deref(), Some("height of row 8"));
        app.apply_undo(&ctx, false);
        finish_job(&mut app, &ctx);
        assert_eq!(app.sheet.row_height(7), ROW_H);
        assert!(!app.undo.can_undo());
        app.apply_undo(&ctx, true);
        finish_job(&mut app, &ctx);
        assert_eq!(app.sheet.row_height(7), 88.5);
        app.add_tab(&ctx);
        assert_eq!(app.sheet.row_height(7), ROW_H);
        app.switch_tab(&ctx, 0);
        assert_eq!(app.sheet.row_height(7), 88.5);
        app.resize_row_height(&ctx, 7, 88.5);
        assert!(!app.busy);
    }

    #[test]
    fn concat_keeps_outlines_anchor_cycling_and_copy_fill_working() {
        let expr = parse_formula(r#"A1&"D4"&B2+C3"#).unwrap();
        let mut spans = Vec::new();
        ref_spans(&expr, &mut spans);
        assert_eq!(spans.len(), 3);
        for (span, cell) in spans.iter().zip(["A1", "B2", "C3"]) {
            let cell: CellRef = cell.parse().unwrap();
            assert_eq!(span, &(None, cell, cell));
        }
        let mut formula = "=A1&B2".to_string();
        assert!(cycle_ref_anchor(&mut formula, 6).is_some());
        assert_eq!(formula, "=A1&$B$2");
        assert_eq!(shift_raw(r#"=A1&"*""#, 1, 1), r#"=(B2&"*")"#);
        assert_eq!(fill_raw(r#"=A1&"*""#, 1, 1), r#"=(B2&"*")"#);
    }

    #[test]
    fn sort_worker_marks_dirty_refreshes_bar_and_undo_restores() {
        let ctx = egui::Context::default();
        let mut app = SheetApp::default();
        app.sheet.set_raw(&CellRef { col: 0, row: 0 }, "2");
        app.sheet.set_raw(&CellRef { col: 0, row: 1 }, "1");
        app.extend_sel(0, 1);
        app.sort_selection(
            &ctx,
            SortDialog {
                range: app.sel_range(),
                key_offset: 0,
                descending: false,
            },
        );
        finish_job(&mut app, &ctx);
        assert!(app.dirty);
        assert_eq!(app.bar_buf, "2");
        assert_eq!(app.sheet.raw(&CellRef { col: 0, row: 0 }), "1");
        app.apply_undo(&ctx, false);
        finish_job(&mut app, &ctx);
        assert_eq!(app.sheet.raw(&CellRef { col: 0, row: 0 }), "2");
        assert!(!app.undo.can_undo());
    }

    #[test]
    fn google_sheets_formula_commit_keeps_formula_bar_quotes() {
        let ctx = egui::Context::default();
        let mut app = SheetApp::default();
        app.sheet.set_raw(&CellRef { col: 0, row: 1 }, "2024-01-15");
        app.select(1, 1);
        let formula = r#"=IF(A2<>"";TEXT(A2;"yyyy-mm");"")"#;
        app.start_edit(Some(formula.into()));
        app.commit(&ctx);
        finish_job(&mut app, &ctx);
        assert_eq!(app.bar_buf, formula);
        assert_eq!(app.sheet.raw(&app.selected), formula);
        assert_eq!(app.sheet.value(&app.selected).display(), "2024-01");
    }

    #[test]
    fn replace_advances_refreshes_hits_and_undo_restores_batch() {
        let ctx = egui::Context::default();
        let mut app = SheetApp::default();
        app.find_text = "cat".into();
        app.replace_text = "dog".into();
        app.sheet.set_raw(&CellRef { col: 0, row: 0 }, "cat");
        app.sheet.set_raw(&CellRef { col: 1, row: 0 }, "CAT");
        app.replace_find(&ctx, false);
        finish_job(&mut app, &ctx);
        assert_eq!(app.selected, CellRef { col: 1, row: 0 });
        assert_eq!(app.find_hits, vec![app.selected]);
        assert!(app.reveal_selection);
        assert!(app.dirty);
        app.replace_find(&ctx, true);
        finish_job(&mut app, &ctx);
        app.refresh_find();
        assert!(app.find_hits.is_empty());
        app.apply_undo(&ctx, false);
        finish_job(&mut app, &ctx);
        app.refresh_find();
        assert_eq!(app.find_hits, vec![app.selected]);
    }

    #[test]
    fn find_updates_on_tab_switch_and_reveals_same_hit() {
        let ctx = egui::Context::default();
        let mut app = SheetApp::default();
        app.find_text = "cat".into();
        app.sheet.set_raw(&CellRef { col: 0, row: 0 }, "cat");
        app.find_step(false);
        assert_eq!(app.selected, CellRef { col: 0, row: 0 });
        assert!(app.reveal_selection);
        app.find_open = true;
        app.close_find(&ctx);
        assert!(!app.find_open);
        app.add_tab(&ctx);
        app.refresh_find();
        assert!(app.find_hits.is_empty());
        app.switch_tab(&ctx, 0);
        app.refresh_find();
        assert_eq!(app.find_hits.len(), 1);
        app.new_doc();
        app.refresh_find();
        assert!(app.find_hits.is_empty());
    }

    #[test]
    fn doc_switch_parks_and_restores_state() {
        let mut app = SheetApp::default();
        app.sheet.set_raw(&CellRef { col: 0, row: 0 }, "doc0");
        app.select(3, 4);
        app.dirty = true;
        app.new_doc();
        // fresh doc: blank sheet, own selection, unique Untitled title
        assert_eq!(app.docs.len(), 2);
        assert_eq!(app.active_doc, 1);
        assert_eq!(app.untitled, 2);
        assert_eq!(app.doc_title(1), "Untitled 2");
        assert!(app.sheet.iter_cells().next().is_none());
        assert!(!app.dirty);
        // parked doc kept its content, selection and dirty flag
        assert_eq!(app.docs[0].sheet.raw(&CellRef { col: 0, row: 0 }), "doc0");
        assert_eq!(app.docs[0].sel, CellRef { col: 3, row: 4 });
        assert!(app.docs[0].dirty);
        assert_eq!(app.doc_title(0), "Untitled 1");
        // switch back restores everything
        app.switch_doc(0);
        assert_eq!(app.sheet.raw(&CellRef { col: 0, row: 0 }), "doc0");
        assert_eq!(app.selected, CellRef { col: 3, row: 4 });
        assert!(app.dirty);
        assert_eq!(app.untitled, 1);
        // and the new doc parked cleanly
        app.switch_doc(1);
        assert!(app.sheet.iter_cells().next().is_none());
        assert!(!app.dirty);
    }

    #[test]
    fn doc_switch_rejects_same_out_of_bounds_and_busy() {
        let mut app = SheetApp::default();
        app.new_doc();
        app.new_doc();
        assert_eq!(app.active_doc, 2);
        app.switch_doc(2); // same doc — no-op
        assert_eq!(app.active_doc, 2);
        app.switch_doc(9); // out of bounds — no-op
        assert_eq!(app.active_doc, 2);
        app.busy = true;
        app.switch_doc(0); // a worker's result must land on its doc
        assert_eq!(app.active_doc, 2);
        app.busy = false;
        app.cycle_doc(false); // backward one
        assert_eq!(app.active_doc, 1);
        app.cycle_doc(true); // forward again
        assert_eq!(app.active_doc, 2);
        app.cycle_doc(true); // forward wraps to the first doc
        assert_eq!(app.active_doc, 0);
        app.cycle_doc(false); // backward wraps to the last
        assert_eq!(app.active_doc, 2);
    }

    #[test]
    fn close_doc_index_adjust_and_last_doc_reset() {
        let mut app = SheetApp::default();
        app.sheet.set_raw(&CellRef { col: 0, row: 0 }, "keep");
        app.new_doc();
        app.new_doc();
        // closing a parked doc before the active one shifts the index;
        // "keep" lived in slot 0 so it's the one that goes away, while
        // the live doc (Untitled 3) stays put
        app.close_doc(0);
        assert_eq!(app.docs.len(), 2);
        assert_eq!(app.active_doc, 1);
        assert!(app.sheet.iter_cells().next().is_none());
        // closing the active doc activates the next one
        app.switch_doc(0);
        app.close_doc(0);
        assert_eq!(app.active_doc, 0);
        assert_eq!(app.docs.len(), 1);
        // closing the last doc leaves a fresh Untitled, never empty
        app.close_doc(0);
        assert_eq!(app.docs.len(), 1);
        assert_eq!(app.active_doc, 0);
        assert!(app.sheet.iter_cells().next().is_none());
        assert!(app.doc_title(0).starts_with("Untitled"));
        // dirty docs prompt instead of closing outright
        app.dirty = true;
        app.close_doc(0);
        assert!(matches!(app.confirm, Some(Confirm::CloseDoc(0))));
        assert_eq!(app.docs.len(), 1); // still there until the answer
    }

    #[test]
    fn close_parked_doc_keeps_live_doc_untouched() {
        let mut app = SheetApp::default();
        app.new_doc();
        // the live doc carries content + a path, like a just-opened file
        app.sheet.set_raw(&CellRef { col: 0, row: 0 }, "live");
        app.file_path = Some(std::path::PathBuf::from("sheet1.csv"));
        assert_eq!(app.active_doc, 1);
        // closing the parked Untitled before it must not clobber the
        // live doc — the old code unparked the neighbour over it
        app.close_doc(0);
        assert_eq!(app.docs.len(), 1);
        assert_eq!(app.active_doc, 0);
        assert_eq!(app.sheet.raw(&CellRef { col: 0, row: 0 }), "live");
        assert_eq!(app.doc_title(0), "sheet1.csv");
        // a stale close index (e.g. a pending Confirm answer after
        // another close) is ignored instead of panicking
        app.close_doc_now(9);
        assert_eq!(app.docs.len(), 1);
        assert_eq!(app.sheet.raw(&CellRef { col: 0, row: 0 }), "live");
    }

    #[test]
    fn open_during_job_queues_and_drains_one_at_a_time() {
        let ctx = egui::Context::default();
        let mut app = SheetApp::default();
        app.busy = true; // simulate a running load
        app.open_doc(&ctx, PathBuf::from("a.csv"));
        app.open_doc(&ctx, PathBuf::from("b.csv"));
        assert_eq!(app.pending_opens.len(), 2);
        // when the job lands the first queued file starts loading —
        // the rest wait for its completion in turn
        app.busy = false;
        app.drain_pending_open(&ctx);
        assert!(app.busy); // open_file's worker started synchronously
        assert_eq!(app.pending_opens.len(), 1);
        app.drain_pending_open(&ctx); // still busy — nothing pops
        assert_eq!(app.pending_opens.len(), 1);
        finish_job(&mut app, &ctx); // a.csv missing -> error lands
        app.drain_pending_open(&ctx);
        assert!(app.busy); // b.csv's turn
        assert!(app.pending_opens.is_empty());
        finish_job(&mut app, &ctx);
        assert!(!app.busy);
    }

    #[test]
    fn open_already_open_file_focuses_tab_instead_of_reloading() {
        let ctx = egui::Context::default();
        let mut app = SheetApp::default();
        // doc 0 = a.csv parked, doc 1 = live Untitled
        app.file_path = Some(PathBuf::from("a.csv"));
        app.new_doc();
        assert_eq!(app.active_doc, 1);
        // re-opening it focuses the tab — no second copy, no worker
        app.open_doc(&ctx, PathBuf::from("a.csv"));
        assert_eq!(app.active_doc, 0);
        assert_eq!(app.docs.len(), 2);
        assert!(!app.busy);
        // repeat picks while busy queue once
        app.busy = true;
        app.open_doc(&ctx, PathBuf::from("b.csv"));
        app.open_doc(&ctx, PathBuf::from("b.csv"));
        assert_eq!(app.pending_opens.len(), 1);
        app.open_doc(&ctx, PathBuf::from("a.csv"));
        assert_eq!(app.pending_opens.len(), 2);
        app.busy = false;
        app.drain_pending_open(&ctx); // b.csv -> worker
        assert!(app.busy);
        finish_job(&mut app, &ctx); // missing file -> error lands
        app.drain_pending_open(&ctx); // a.csv -> focuses doc 0, no job
        assert!(!app.busy);
        assert_eq!(app.active_doc, 0);
        assert!(app.pending_opens.is_empty());
    }

    #[test]
    fn cancel_detaches_job_and_discards_result() {
        let ctx = egui::Context::default();
        let mut app = SheetApp::default();
        app.open_file(&ctx, PathBuf::from("missing.csv"));
        assert!(app.busy);
        app.detach_job();
        assert!(!app.busy);
        assert!(app.job_rx.is_none());
        // the detached worker's late result has nowhere to land
        app.poll_job(&ctx);
        assert!(!app.busy);
        assert!(app.file_path.is_none());
    }

    #[test]
    fn doc_switch_resets_transients_but_keeps_clip() {
        let ctx = egui::Context::default();
        let mut app = SheetApp::default();
        app.new_doc();
        app.editing = true;
        app.edit_buf = "half-typed".into();
        app.sel_drag = true;
        app.grid_menu = Some((egui::pos2(1.0, 2.0), 0, false));
        app.pending_big = Some(BigOp::ClearFmt);
        app.clip = Some(Clip {
            range: (0, 0, 0, 0),
            text: "x".into(),
            styles: vec![vec![None]],
            cut: false,
        });
        app.switch_doc(0);
        // half-finished interactions must not leak across documents
        assert!(!app.editing);
        assert!(!app.sel_drag);
        assert!(app.grid_menu.is_none());
        assert!(app.pending_big.is_none());
        // the clipboard stays app-global — paste works across docs
        assert!(app.clip.is_some());
        let _ = ctx; // switch_doc doesn't need it; kept for the pattern
    }
}

#[cfg(test)]
mod big_sel_tests {
    use super::*;

    #[test]
    fn range_cells_counts_the_rect() {
        assert_eq!(range_cells(0, 0, 0, 0), 1);
        assert_eq!(range_cells(0, 1, 0, 1), 4);
        assert_eq!(
            range_cells(0, VISIBLE_COLS - 1, 0, VISIBLE_ROWS - 1),
            VISIBLE_COLS as u64 * VISIBLE_ROWS as u64
        );
    }

    #[test]
    fn huge_sel_threshold_trips_on_select_all_not_on_a_column_of_one() {
        assert!(range_cells(0, VISIBLE_COLS - 1, 0, VISIBLE_ROWS - 1) > HUGE_SEL);
        assert!(range_cells(0, 0, 0, HUGE_SEL as u32 - 1) <= HUGE_SEL);
        assert!(range_cells(0, 0, 0, HUGE_SEL as u32) > HUGE_SEL);
    }

    #[test]
    fn used_sel_range_clamps_to_used_plus_margin() {
        let mut app = SheetApp::default();
        app.sel_anchor = CellRef { col: 0, row: 0 };
        app.selected = CellRef {
            col: VISIBLE_COLS - 1,
            row: VISIBLE_ROWS - 1,
        };
        // empty sheet → A1 only
        assert_eq!(app.used_sel_range(), Some((0, 0, 0, 0)));
        // cell at D5 → used range A1:D5 + one row/col margin → A1:E6
        app.sheet.set_raw(&CellRef { col: 3, row: 4 }, "x");
        assert_eq!(app.used_sel_range(), Some((0, 4, 0, 5)));
        // a selection inside the used range clamps to itself
        app.selected = CellRef { col: 1, row: 1 };
        assert_eq!(app.used_sel_range(), Some((0, 1, 0, 1)));
        // a selection fully outside used+margin has nothing to clamp to
        app.sel_anchor = CellRef { col: 10, row: 10 };
        app.selected = CellRef { col: 20, row: 20 };
        assert_eq!(app.used_sel_range(), None);
    }

    #[test]
    fn apply_border_merges_per_side_and_honors_perimeter() {
        let e = |w| BorderEdge {
            weight: w,
            color: None,
        };
        let rng = (1, 3, 1, 3); // B2:D4
        let mut st = Style::default();
        st.bold = true;
        // All borders on an interior cell writes every side thin
        apply_border(&mut st, 2, 2, rng, BorderOp::All);
        let b = st.borders.unwrap();
        for side in [b.left, b.right, b.top, b.bottom] {
            assert_eq!(side, Some(e(BorderWeight::Thin)));
        }
        // Outside on a corner writes only its perimeter sides and merges
        let mut st = Style::default();
        apply_border(&mut st, 1, 1, rng, BorderOp::Outside);
        let b = st.borders.unwrap();
        assert_eq!(b.left, Some(e(BorderWeight::Thin)));
        assert_eq!(b.top, Some(e(BorderWeight::Thin)));
        assert_eq!(b.right, None);
        assert_eq!(b.bottom, None);
        // ThickOutside on the far corner adds thick sides, keeps the
        // thin ones already set — side ops merge, not replace
        apply_border(&mut st, 3, 3, rng, BorderOp::ThickOutside);
        let b = st.borders.unwrap();
        assert_eq!(b.left, Some(e(BorderWeight::Thin)));
        assert_eq!(b.top, Some(e(BorderWeight::Thin)));
        assert_eq!(b.right, Some(e(BorderWeight::Thick)));
        assert_eq!(b.bottom, Some(e(BorderWeight::Thick)));
        // ThickOutside on an interior cell adds nothing, set stays Some
        apply_border(&mut st, 2, 2, rng, BorderOp::ThickOutside);
        assert_eq!(st.borders.unwrap(), b);
        // Bottom merges a thin bottom without touching the sides
        let mut st = Style::default();
        apply_border(&mut st, 2, 2, rng, BorderOp::Bottom);
        let b2 = st.borders.unwrap();
        assert_eq!(b2.bottom, Some(e(BorderWeight::Thin)));
        assert_eq!(b2.left, None);
        // Clear drops only the borders field
        let mut st = Style {
            bold: true,
            ..Default::default()
        };
        apply_border(&mut st, 2, 2, rng, BorderOp::All);
        apply_border(&mut st, 2, 2, rng, BorderOp::Clear);
        assert_eq!(st.borders, None);
        assert!(st.bold);
    }
}
