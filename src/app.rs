use eframe::egui;
use rustsheet::csv_io;
use rustsheet::engine::Sheet;
use rustsheet::model::{CellRef, Value};
use rustsheet::undo::UndoStack;
use std::path::PathBuf;

const ROW_H: f32 = 24.0;
const COL_W: f32 = 90.0;
const HEADER_H: f32 = 24.0;
const HEADER_W: f32 = 60.0;
const VISIBLE_COLS: u32 = 702;
const VISIBLE_ROWS: u32 = 1_000_000;

pub struct SheetApp {
    sheet: Sheet,
    undo: UndoStack,
    selected: CellRef,
    /// in-cell editor state
    editing: bool,
    edit_buf: String,
    /// formula-bar buffer mirrors selected raw
    bar_buf: String,
    file_path: Option<PathBuf>,
    status: String,
    /// per-column pixel widths, draggable via header separators
    col_widths: Vec<f32>,
    /// manual scroll offset in content pixels
    scroll: egui::Vec2,
    /// column being resized (index), set when drag starts on a header grip
    resize_col: Option<usize>,
    /// scrollbar being dragged: 0=none, 1=vertical, 2=horizontal
    sb_drag: u8,
    /// pointer offset inside the thumb when the drag started
    sb_grab: f32,
    /// last laid-out grid rect (screen space), for scroll-to-selection
    area: egui::Rect,
    /// selection as of the previous frame; keep-visible only applies on change
    last_sel: CellRef,
    /// a load/recalc job is running on a worker thread
    busy: bool,
    /// receives the sheet back when the worker finishes
    job_rx: Option<std::sync::mpsc::Receiver<JobDone>>,
    /// unsaved changes since last save/load
    dirty: bool,
    /// an action waiting for the user's save/discard/cancel answer
    confirm: Option<Confirm>,
}

/// What to do after the user answers the unsaved-changes dialog.
enum Confirm {
    Exit,
    Open(PathBuf),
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
}

impl Default for SheetApp {
    fn default() -> Self {
        Self {
            sheet: Sheet::new(),
            undo: UndoStack::new(),
            selected: CellRef { col: 0, row: 0 },
            editing: false,
            edit_buf: String::new(),
            bar_buf: String::new(),
            file_path: None,
            status: "Ready".into(),
            col_widths: vec![COL_W; VISIBLE_COLS as usize],
            scroll: egui::Vec2::ZERO,
            resize_col: None,
            sb_drag: 0,
            sb_grab: 0.0,
            area: egui::Rect::ZERO,
            last_sel: CellRef { col: 0, row: 0 },
            busy: false,
            job_rx: None,
            dirty: false,
            confirm: None,
        }
    }
}

impl SheetApp {
    /// Move the sheet + undo stack to a worker thread, run `f` on them and
    /// send the result back through `job_rx`. While a job is in flight the
    /// UI keeps repainting and `busy` blocks new mutations.
    fn run_job(
        &mut self,
        ctx: egui::Context,
        status: &str,
        f: impl FnOnce(Sheet, UndoStack) -> JobDone + Send + 'static,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status = status.to_string();
        let (tx, rx) = std::sync::mpsc::channel();
        self.job_rx = Some(rx);
        // clone so the UI keeps showing the current sheet while the job runs
        let sheet = self.sheet.clone();
        let undo = self.undo.clone();
        std::thread::spawn(move || {
            eprintln!("[job] worker started");
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(sheet, undo)))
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
                    self.busy = false;
                    self.status = "Job failed".into();
                    return;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Ok(done) => {
                    if let Some(s) = done.sheet {
                        self.sheet = s;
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
                            f.layout_no_wrap(
                                text,
                                egui::FontId::monospace(12.0),
                                egui::Color32::BLACK,
                            )
                            .size()
                            .x
                        });
                        self.col_widths[c] = (w + 14.0).clamp(30.0, 400.0);
                    }
                    self.bar_buf = self.sheet.raw(&self.selected).to_string();
                    self.busy = false;
                    self.job_rx = None;
                }
            }
        }
    }

    fn apply_undo(&mut self, ctx: &egui::Context, redo: bool) {
        self.run_job(
            ctx.clone(),
            if redo { "Redoing…" } else { "Undoing…" },
            move |mut sheet, mut undo| {
                let changed = if redo {
                    undo.redo(&mut sheet)
                } else {
                    undo.undo(&mut sheet)
                };
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Ready".into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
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
            move |mut sheet, mut undo| {
                let changed = undo.record(&mut sheet, &sel, &buf);
                JobDone {
                    sheet: Some(sheet),
                    undo: Some(undo),
                    status: "Ready".into(),
                    file_path: None,
                    dirty: changed.then_some(true),
                    col_w: None,
                }
            },
        );
    }

    /// Width of column `c` fitted to the widest displayed cell. The worker
    /// finds the longest display text; `poll_job` measures its exact width.
    fn autofit_col(&mut self, ctx: &egui::Context, c: usize) {
        self.run_job(ctx.clone(), "Auto-fitting…", move |sheet, undo| {
            let mut widest = String::new();
            for (r, cell) in sheet.iter_cells() {
                if r.col as usize == c {
                    let t = cell.value.display();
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
            }
        });
    }

    fn start_edit(&mut self, initial: Option<String>) {
        self.edit_buf = match initial {
            Some(s) => s,
            None => self.sheet.raw(&self.selected).to_string(),
        };
        self.editing = true;
    }

    fn select(&mut self, col: u32, row: u32) {
        self.selected = CellRef {
            col: col.min(VISIBLE_COLS - 1),
            row: row.min(VISIBLE_ROWS - 1),
        };
        self.bar_buf = self.sheet.raw(&self.selected).to_string();
    }

    fn open_file(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.editing = false;
        self.run_job(
            ctx.clone(),
            &format!("Loading {}…", path.display()),
            move |old_sheet, old_undo| match csv_io::load_file(&path) {
                Ok(sheet) => JobDone {
                    sheet: Some(sheet),
                    undo: Some(UndoStack::new()),
                    status: format!("Loaded {}", path.display()),
                    file_path: Some(path),
                    dirty: Some(false),
                    col_w: None,
                },
                Err(e) => JobDone {
                    sheet: Some(old_sheet),
                    undo: Some(old_undo),
                    status: format!("Open failed: {e}"),
                    file_path: None,
                    dirty: None,
                    col_w: None,
                },
            },
        );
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
        match csv_io::save_file(&self.sheet, &path) {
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
        self.poll_job(ctx);

        // intercept the window close button when there are unsaved changes
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.dirty && self.confirm.is_none() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.confirm = Some(Confirm::Exit);
            }
        }
        // ---- global keys ----
        let ctrl = ctx.input(|i| i.modifiers.ctrl);
        let shift = ctx.input(|i| i.modifiers.shift);
        if !self.busy && ctrl && ctx.input(|i| i.key_pressed(egui::Key::Z)) {
            self.apply_undo(ctx, shift);
        }
        if !self.busy && ctrl && ctx.input(|i| i.key_pressed(egui::Key::Y)) {
            self.apply_undo(ctx, true);
        }

        // ---- toolbar ----
        egui::TopBottomPanel::top("menu").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .add(egui::Button::image(
                        egui::Image::new(egui::include_image!("../assets/open.png"))
                            .fit_to_exact_size(egui::vec2(20.0, 20.0)),
                    ))
                    .on_hover_text("Open CSV")
                    .clicked()
                {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("CSV", &["csv"])
                        .pick_file()
                    {
                        if self.dirty {
                            self.confirm = Some(Confirm::Open(p));
                        } else {
                            self.open_file(ctx, p);
                        }
                    }
                }
                if ui
                    .add(egui::Button::image(
                        egui::Image::new(egui::include_image!("../assets/save.png"))
                            .fit_to_exact_size(egui::vec2(20.0, 20.0)),
                    ))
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
                if ui
                    .add(egui::Button::image(
                        egui::Image::new(egui::include_image!("../assets/saveas.png"))
                            .fit_to_exact_size(egui::vec2(20.0, 20.0)),
                    ))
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
                if ui
                    .add(egui::Button::image(
                        egui::Image::new(egui::include_image!("../assets/export.png"))
                            .fit_to_exact_size(egui::vec2(20.0, 20.0)),
                    ))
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
                if ui
                    .add(egui::Button::image(
                        egui::Image::new(egui::include_image!("../assets/undo.png"))
                            .fit_to_exact_size(egui::vec2(20.0, 20.0)),
                    ))
                    .on_hover_text("Undo")
                    .clicked()
                {
                    self.apply_undo(ctx, false);
                }
                if ui
                    .add(egui::Button::image(
                        egui::Image::new(egui::include_image!("../assets/redo.png"))
                            .fit_to_exact_size(egui::vec2(20.0, 20.0)),
                    ))
                    .on_hover_text("Redo")
                    .clicked()
                {
                    self.apply_undo(ctx, true);
                }
            });
        });

        // ---- formula bar ----
        egui::TopBottomPanel::top("bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.monospace(format!("{}", self.selected));
                ui.label("fx");
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.bar_buf)
                        .desired_width(f32::INFINITY)
                        .font(egui::TextStyle::Monospace),
                );
                if !self.busy && resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
                {
                    let sel = self.selected;
                    let buf = self.bar_buf.clone();
                    self.run_job(
                        ctx.clone(),
                        "Recalculating…",
                        move |mut sheet, mut undo| {
                            let changed = undo.record(&mut sheet, &sel, &buf);
                            JobDone {
                                sheet: Some(sheet),
                                undo: Some(undo),
                                status: "Ready".into(),
                                file_path: None,
                                dirty: changed.then_some(true),
                                col_w: None,
                            }
                        },
                    );
                }
                if resp.changed() {
                    self.editing = false;
                }
            });
        });

        // ---- status ----
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.monospace(format!("{}", self.selected));
                ui.separator();
                let v = self.sheet.value(&self.selected);
                ui.label(match v {
                    Value::Empty => String::new(),
                    _ => v.display(),
                });
                ui.separator();
                if self.busy {
                    ui.add(egui::Spinner::new().size(14.0));
                }
                ui.label(&self.status);
            });
        });

        // ---- grid ----
        egui::CentralPanel::default().show(ctx, |ui| {
            // keyboard nav + edit triggers when grid focused conceptually
            if !self.busy && !self.editing {
                if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                    self.select(self.selected.col, self.selected.row + 1);
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowUp) && self.selected.row > 0) {
                    self.select(self.selected.col, self.selected.row - 1);
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                    self.select(self.selected.col + 1, self.selected.row);
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowLeft) && self.selected.col > 0) {
                    self.select(self.selected.col - 1, self.selected.row);
                }
                if ui.input(|i| i.key_pressed(egui::Key::F2)) {
                    self.start_edit(None);
                }
                if ui.input(|i| i.key_pressed(egui::Key::Delete)) {
                    let sel = self.selected;
                    self.run_job(
                        ctx.clone(),
                        "Recalculating…",
                        move |mut sheet, mut undo| {
                            let changed = undo.record(&mut sheet, &sel, "");
                            JobDone {
                                sheet: Some(sheet),
                                undo: Some(undo),
                                status: "Ready".into(),
                                file_path: None,
                                dirty: changed.then_some(true),
                                col_w: None,
                            }
                        },
                    );
                }
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    self.select(self.selected.col, self.selected.row + 1);
                }
                // Home / End / PageUp / PageDown (+Ctrl variants)
                let page = ((self.area.height() - HEADER_H) / ROW_H).max(1.0) as u32;
                if ui.input(|i| i.key_pressed(egui::Key::Home)) {
                    if ctrl {
                        self.select(0, 0);
                    } else {
                        self.select(0, self.selected.row);
                    }
                }
                if ui.input(|i| i.key_pressed(egui::Key::End)) {
                    if ctrl {
                        self.select(self.sheet.max_col(), self.sheet.max_row());
                    } else {
                        self.select(self.sheet.max_col(), self.selected.row);
                    }
                }
                if ui.input(|i| i.key_pressed(egui::Key::PageDown)) {
                    if ctrl {
                        self.select(self.selected.col, VISIBLE_ROWS - 1);
                    } else {
                        self.select(self.selected.col, self.selected.row.saturating_add(page));
                    }
                }
                if ui.input(|i| i.key_pressed(egui::Key::PageUp)) {
                    if ctrl {
                        self.select(self.selected.col, 0);
                    } else {
                        self.select(self.selected.col, self.selected.row.saturating_sub(page));
                    }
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
            let content_h = HEADER_H + VISIBLE_ROWS as f32 * ROW_H;

            // grid occupies all remaining space
            let area = ui.available_rect_before_wrap();
            self.area = area;
            let (resp, painter) = ui.allocate_painter(area.size(), egui::Sense::click_and_drag());

            // --- scroll ---
            // grid fills the window; consume the wheel wherever the cursor is
            let d = ui.input(|i| i.raw_scroll_delta);
            self.scroll -= d;
            let max_x = (content_w - area.width()).max(0.0);
            let max_y = (content_h - area.height()).max(0.0);
            self.scroll.x = self.scroll.x.clamp(0.0, max_x);
            self.scroll.y = self.scroll.y.clamp(0.0, max_y);
            // keep selection visible — ONLY when it changed (keyboard nav).
            // Running this every frame would yank scroll back to the selection
            // and make wheel/thumb scrolling impossible.
            if self.selected != self.last_sel {
                self.last_sel = self.selected;
                let sel_w = self.col_widths[self.selected.col as usize];
                let sel_x0 = col_x[self.selected.col as usize];
                let sel_x1 = sel_x0 + sel_w;
                let vis_x0 = self.scroll.x + HEADER_W;
                let vis_x1 = self.scroll.x + area.width();
                if sel_x0 < vis_x0 {
                    self.scroll.x -= vis_x0 - sel_x0;
                } else if sel_x1 > vis_x1 {
                    self.scroll.x += sel_x1 - vis_x1;
                }
                let sel_y0 = HEADER_H + self.selected.row as f32 * ROW_H;
                let sel_y1 = sel_y0 + ROW_H;
                let vis_y0 = self.scroll.y + HEADER_H;
                let vis_y1 = self.scroll.y + area.height();
                if sel_y0 < vis_y0 {
                    self.scroll.y -= vis_y0 - sel_y0;
                } else if sel_y1 > vis_y1 {
                    self.scroll.y += sel_y1 - vis_y1;
                }
            }
            // --- scrollbar drag & track clicks ---
            const SB_W: f32 = 8.0;
            let vtrack = egui::Rect::from_min_max(
                egui::pos2(area.right() - SB_W, area.top() + HEADER_H),
                area.max,
            );
            let htrack = egui::Rect::from_min_max(
                egui::pos2(area.left() + HEADER_W, area.bottom() - SB_W),
                egui::pos2(area.right(), area.bottom()),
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
            if resp.drag_started() {
                if let Some(p) = resp.interact_pointer_pos() {
                    let ly = p.y - area.top();
                    let lx = p.x - area.left() + off.x;
                    if ly < HEADER_H && lx > HEADER_W {
                        self.resize_col = (0..ncols)
                            .find(|&c| (col_x[c + 1] - lx).abs() < 4.0)
                            .map(|c| c);
                        // only a boundary counts; find nearest edge
                        if self.resize_col.is_none() {
                            self.resize_col = (0..ncols).find(|&c| {
                                (col_x[c + 1] - lx).abs()
                                    == (0..ncols)
                                        .map(|k| (col_x[k + 1] - lx).abs())
                                        .fold(f32::INFINITY, f32::min)
                            });
                        }
                    }
                }
            }
            if let Some(c) = self.resize_col {
                if resp.dragged() {
                    let dx = ui.input(|i| i.pointer.delta().x);
                    self.col_widths[c] = (self.col_widths[c] + dx).clamp(30.0, 400.0);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                } else {
                    self.resize_col = None;
                }
            }
            // hover cursor on header edges
            if resp.hovered() && self.resize_col.is_none() {
                if let Some(p) = ui.input(|i| i.pointer.hover_pos()) {
                    let ly = p.y - area.top();
                    let lx = p.x - area.left() + off.x;
                    if ly < HEADER_H && lx > HEADER_W {
                        let near_edge = (0..ncols).any(|c| (col_x[c + 1] - lx).abs() < 4.0);
                        if near_edge {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                        }
                    }
                }
            }

            // --- cells ---
            let cells_band = egui::Rect::from_min_max(
                egui::pos2(area.left() + HEADER_W, area.top() + HEADER_H),
                area.max,
            );
            let cell_p = painter.with_clip_rect(cells_band);
            let first_col = (0..ncols).find(|&c| col_x[c + 1] > off.x).unwrap_or(0) as u32;
            let last_col = ((0..ncols)
                .find(|&c| col_x[c] >= off.x + area.width())
                .unwrap_or(ncols)) as u32;
            let first_row = ((off.y - HEADER_H).max(0.0) / ROW_H) as u32;
            let last_row = (((off.y + area.height() - HEADER_H).max(0.0) / ROW_H).ceil() as u32)
                .min(VISIBLE_ROWS);
            for row in first_row..last_row {
                for col in first_col..last_col.min(VISIBLE_COLS) {
                    let c = col as usize;
                    let rect = egui::Rect::from_min_size(
                        to_screen(col_x[c], HEADER_H + row as f32 * ROW_H),
                        egui::vec2(col_x[c + 1] - col_x[c], ROW_H),
                    );
                    let cr = CellRef { col, row };
                    let is_sel = cr == self.selected;

                    if is_sel && self.editing {
                        let er = ui.put(
                            rect,
                            egui::TextEdit::singleline(&mut self.edit_buf)
                                .font(egui::TextStyle::Monospace)
                                .desired_width(rect.width()),
                        );
                        er.request_focus();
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
                        if !matches!(val, Value::Empty) {
                            let (text, color) = match val {
                                Value::Error(e) => {
                                    (e.clone(), egui::Color32::from_rgb(220, 60, 60))
                                }
                                _ => (val.display(), ui.visuals().text_color()),
                            };
                            let right = matches!(val, Value::Number(_) | Value::Date(_));
                            let clipped = cell_p.with_clip_rect(rect.shrink(2.0));
                            clipped.text(
                                if right {
                                    egui::pos2(rect.right() - 4.0, rect.center().y)
                                } else {
                                    egui::pos2(rect.left() + 4.0, rect.center().y)
                                },
                                if right {
                                    egui::Align2::RIGHT_CENTER
                                } else {
                                    egui::Align2::LEFT_CENTER
                                },
                                text,
                                egui::FontId::monospace(12.0),
                                color,
                            );
                        }
                        if is_sel {
                            cell_p.rect_stroke(
                                rect,
                                0.0,
                                egui::Stroke::new(2.0, egui::Color32::from_rgb(33, 115, 70)),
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
                let y = to_screen(0.0, HEADER_H + row as f32 * ROW_H).y;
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

            // --- clicks: select / edit ---
            if resp.clicked() {
                if let Some(p) = resp.interact_pointer_pos() {
                    let lx = p.x - area.left() + off.x;
                    let ly = p.y - area.top() + off.y;
                    if lx > HEADER_W
                        && ly > HEADER_H
                        && self.resize_col.is_none()
                        && !vtrack.contains(p)
                        && !htrack.contains(p)
                    {
                        let col = (0..ncols).find(|&c| lx < col_x[c + 1]);
                        let row = ((ly - HEADER_H) / ROW_H) as u32;
                        if let Some(c) = col {
                            let col = c as u32;
                            if self.editing {
                                self.commit(ctx);
                            }
                            if self.selected == (CellRef { col, row }) {
                                self.start_edit(None);
                            } else {
                                self.select(col, row);
                            }
                        }
                    }
                }
            }
            if resp.double_clicked() {
                if let Some(p) = resp.interact_pointer_pos() {
                    let lx = p.x - area.left() + off.x;
                    let sly = p.y - area.top();
                    if sly < HEADER_H {
                        // double-click a column boundary in the header -> auto-fit
                        if lx > HEADER_W {
                            if let Some(c) = (0..ncols).find(|&c| (col_x[c + 1] - lx).abs() < 4.0) {
                                self.autofit_col(ctx, c);
                            }
                        }
                    } else {
                        let ly = sly + off.y;
                        if lx > HEADER_W && ly > HEADER_H {
                            let col = (0..ncols).find(|&c| lx < col_x[c + 1]);
                            let row = ((ly - HEADER_H) / ROW_H) as u32;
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
                if x + w < area.left() + HEADER_W || x > area.right() {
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
                    egui::FontId::monospace(12.0),
                    hdr_fg,
                );
                painter.rect_stroke(r, 0.0, hdr_line, egui::StrokeKind::Inside);
            }

            // row headers
            for row in 0..VISIBLE_ROWS {
                let y = area.top() + HEADER_H + row as f32 * ROW_H - off.y;
                if y + ROW_H < area.top() + HEADER_H || y > area.bottom() {
                    continue;
                }
                let r = egui::Rect::from_min_size(
                    egui::pos2(area.left(), y),
                    egui::vec2(HEADER_W, ROW_H),
                );
                painter.rect_filled(
                    r,
                    0.0,
                    if row == self.selected.row {
                        sel_hdr_bg
                    } else {
                        hdr_bg
                    },
                );
                painter.with_clip_rect(r).text(
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("{}", row + 1),
                    egui::FontId::monospace(12.0),
                    hdr_fg,
                );
                painter.rect_stroke(r, 0.0, hdr_line, egui::StrokeKind::Inside);
            }

            // corner box
            painter.rect_filled(
                egui::Rect::from_min_size(area.min, egui::vec2(HEADER_W, HEADER_H)),
                0.0,
                egui::Color32::from_gray(140),
            );

            // --- scrollbars (thumbs drawn from shared geometry) ---
            let sb = egui::Color32::from_black_alpha(120);
            if max_y > 0.0 {
                painter.rect_filled(vthumb, 3.0, sb);
            }
            if max_x > 0.0 {
                painter.rect_filled(hthumb, 3.0, sb);
            }
            let _ = grid_id;
        });

        // ---- unsaved changes dialog ----
        if self.confirm.is_some() {
            let mut answer: Option<Option<bool>> = None; // Some(true)=save, Some(false)=discard, None=cancel
            egui::Window::new("Unsaved changes")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    ui.label("The document has unsaved changes. Save before continuing?");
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
                            // clear dirty so it isn't cancelled again
                            self.dirty = false;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        None => {}
                    },
                    Some(Confirm::Open(p)) => match save {
                        Some(true) => {
                            if self.save_current() {
                                self.open_file(ctx, p);
                            }
                        }
                        Some(false) => {
                            self.dirty = false;
                            self.open_file(ctx, p);
                        }
                        None => {}
                    },
                    None => {}
                }
            }
        }
    }
}

pub fn run() -> eframe::Result<()> {
    eframe::run_native(
        "RustSheet",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([1100.0, 700.0]),
            ..Default::default()
        },
        Box::new(|cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            Ok(Box::new(SheetApp::default()))
        }),
    )
}
