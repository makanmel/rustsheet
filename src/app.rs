use eframe::egui;
use rustsheet::csv_io;
use rustsheet::engine::Sheet;
use rustsheet::model::{CellRef, Style, Value};
use rustsheet::undo::UndoStack;
use std::path::PathBuf;

const ROW_H: f32 = 24.0;
const COL_W: f32 = 90.0;
const HEADER_H: f32 = 24.0;
const HEADER_W: f32 = 60.0;
const VISIBLE_COLS: u32 = 702;
const VISIBLE_ROWS: u32 = 1_000_000;
/// scrollbar strip width (classic, always-on layout)
const SB_W: f32 = 12.0;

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
    file_path: Option<PathBuf>,
    status: String,
    /// per-column pixel widths, draggable via header separators
    col_widths: Vec<f32>,
    /// manual scroll offset in content pixels
    scroll: egui::Vec2,
    /// column being resized (index), set when drag starts on a header grip
    resize_col: Option<usize>,
    /// right-click popup over a header: (screen pos, row/col index, is_row)
    grid_menu: Option<(egui::Pos2, u32, bool)>,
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
            sel_anchor: CellRef { col: 0, row: 0 },
            sel_drag: false,
            suppress_click: false,
            editing: false,
            edit_buf: String::new(),
            bar_buf: String::new(),
            file_path: None,
            status: "Ready".into(),
            col_widths: vec![COL_W; VISIBLE_COLS as usize],
            scroll: egui::Vec2::ZERO,
            resize_col: None,
            grid_menu: None,
            sb_drag: 0,
            sb_grab: 0.0,
            area: egui::Rect::ZERO,
            last_sel: CellRef { col: 0, row: 0 },
            busy: false,
            job_rx: None,
            dirty: false,
            confirm: None,
            show_help: false,
            clip: None,
            fill_drag: None,
            pick_text: [0, 0, 0],
            pick_fill: [255, 255, 255],
            recent_text: std::collections::VecDeque::new(),
            recent_fill: std::collections::VecDeque::new(),
            font_faces: std::collections::HashSet::new(),
        }
    }
}

/// Load the `FONTS` table faces from the OS font directory and register
/// them with egui. Each file becomes a `FontFamily::Name` — variants are
/// separate families ("Arial Italic") since egui has no style axis.
/// Faces that can't be read are skipped; egui's default fonts stay as
/// the fallback tail of every registered family.
fn load_system_fonts(ctx: &egui::Context) -> std::collections::HashSet<String> {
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
    ctx.set_fonts(defs);
    registered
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

/// Load `.xlsx` via xlsx_io, everything else via csv_io.
fn load_any(path: &std::path::Path) -> Result<Sheet, String> {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("xlsx"))
    {
        rustsheet::xlsx_io::load_file(path)
    } else {
        csv_io::load_file(path)
    }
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
            ui.visuals().widgets.inactive.bg_stroke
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
        ui.visuals().widgets.inactive.bg_stroke,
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

    /// Autofill: repeat/increment the anchor's raw content down/up the
    /// dragged range — formulas get their refs shifted, numbers & dates
    /// increment stepwise, literals repeat.
    fn autofill(&mut self, ctx: &egui::Context, anchor: CellRef, target: CellRef) {
        self.run_job(ctx.clone(), "Filling…", move |mut sheet, mut undo| {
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
            }
        });
    }

    /// FontId for a styled cell: the family+variant face when
    /// registered, else monospace (bold then falls back to faux-bold).
    fn cell_font(&self, st: Option<&Style>) -> egui::FontId {
        if let Some(i) = st.and_then(|s| s.font) {
            let base = rustsheet::model::FONTS.get(i as usize).map(|f| f.0);
            if let Some(base) = base {
                let variant = match (
                    st.map(|s| s.bold).unwrap_or(false),
                    st.map(|s| s.italic).unwrap_or(false),
                ) {
                    (true, true) => format!("{base} Bold Italic"),
                    (true, false) => format!("{base} Bold"),
                    (false, true) => format!("{base} Italic"),
                    (false, false) => base.to_string(),
                };
                if self.font_faces.contains(&variant) {
                    return egui::FontId::new(12.0, egui::FontFamily::Name(variant.into()));
                }
                if self.font_faces.contains(base) {
                    return egui::FontId::new(12.0, egui::FontFamily::Name(base.into()));
                }
            }
        }
        egui::FontId::monospace(12.0)
    }

    /// Push a color to the front of an MRU list (deduped, capped at 10 —
    /// one full palette row).
    fn remember(q: &mut std::collections::VecDeque<[u8; 3]>, c: [u8; 3]) {
        q.retain(|&x| x != c);
        q.push_front(c);
        q.truncate(10);
    }

    /// Apply a style mutation to every selected cell. Styles don't affect
    /// values, so no recalc/job needed — mutate in place, mark dirty.
    /// The whole range is one undo step.
    fn restyle_sel(&mut self, f: impl Fn(&mut Style)) {
        if self.busy {
            return;
        }
        self.undo.begin_batch();
        for cell in self.sel_cells() {
            let mut st = self.sheet.style(&cell).copied().unwrap_or_default();
            f(&mut st);
            self.undo.record_style(&mut self.sheet, &cell, Some(st));
        }
        self.undo.end_batch();
        self.dirty = true;
        self.status = "Styled".into();
    }

    /// Width of column `c` fitted to the widest displayed cell. The worker
    /// finds the longest display text; `poll_job` measures its exact width.
    fn autofit_col(&mut self, ctx: &egui::Context, c: usize) {
        self.run_job(ctx.clone(), "Auto-fitting…", move |sheet, undo| {
            let mut widest = String::new();
            for (r, cell) in sheet.iter_cells() {
                if r.col as usize == c {
                    let t = cell.value.display_fmt(cell.style.as_deref());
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
        self.sel_anchor = self.selected;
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

    fn in_sel(&self, cr: CellRef) -> bool {
        let (c0, c1, r0, r1) = self.sel_range();
        cr.col >= c0 && cr.col <= c1 && cr.row >= r0 && cr.row <= r1
    }

    fn sel_cells(&self) -> Vec<CellRef> {
        let (c0, c1, r0, r1) = self.sel_range();
        let mut v = Vec::new();
        for row in r0..=r1 {
            for col in c0..=c1 {
                v.push(CellRef { col, row });
            }
        }
        v
    }

    /// Selection contents as a TSV block (rows → \n, cols → \t) for the
    /// clipboard — the paste path already expands TSV at the target.
    fn sel_tsv(&self) -> String {
        let (c0, c1, r0, r1) = self.sel_range();
        (r0..=r1)
            .map(|row| {
                (c0..=c1)
                    .map(|col| self.sheet.raw(&CellRef { col, row }).to_string())
                    .collect::<Vec<_>>()
                    .join("\t")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Styles over the selection range, aligned with `sel_tsv()`'s
    /// rows/columns — copied into `Clip` so pastes can restore them.
    fn sel_styles(&self) -> Vec<Vec<Option<Style>>> {
        let (c0, c1, r0, r1) = self.sel_range();
        (r0..=r1)
            .map(|row| {
                (c0..=c1)
                    .map(|col| self.sheet.style(&CellRef { col, row }).copied())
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
        self.run_job(ctx.clone(), label, move |mut sheet, mut undo| {
            let before = sheet.clone();
            match op {
                GridOp::InsertRow(i) => sheet.insert_row(i),
                GridOp::DeleteRow(i) => sheet.delete_row(i),
                GridOp::InsertCol(i) => sheet.insert_col(i),
                GridOp::DeleteCol(i) => sheet.delete_col(i),
            }
            undo.record_sheet(&before, &sheet);
            JobDone {
                sheet: Some(sheet),
                undo: Some(undo),
                status: "Done".into(),
                file_path: None,
                dirty: Some(true),
                col_w: None,
            }
        });
    }

    fn open_file(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.editing = false;
        self.run_job(
            ctx.clone(),
            &format!("Loading {}…", path.display()),
            move |old_sheet, old_undo| match load_any(&path) {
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
        let r = if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("xlsx"))
        {
            rustsheet::xlsx_io::save_file(&self.sheet, &path)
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
                        .add_filter("Spreadsheet", &["csv", "xlsx"])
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
                ui.separator();
                // ---- cell formatting ----
                // font family combobox — only faces that loaded
                {
                    let cur_font = self
                        .sheet
                        .style(&self.selected)
                        .and_then(|s| s.font)
                        .and_then(|i| rustsheet::model::FONTS.get(i as usize))
                        .map(|f| f.0)
                        .unwrap_or("Default");
                    let avail: Vec<(usize, &'static str)> = rustsheet::model::FONTS
                        .iter()
                        .enumerate()
                        .filter(|(_, f)| self.font_faces.contains(f.0))
                        .map(|(i, f)| (i, f.0))
                        .collect();
                    let mut new_font: Option<Option<u8>> = None;
                    egui::ComboBox::from_id_salt("cell_font")
                        .width(110.0)
                        .selected_text(cur_font)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(cur_font == "Default", "Default")
                                .clicked()
                            {
                                new_font = Some(None);
                            }
                            for &(i, name) in &avail {
                                if ui.selectable_label(cur_font == name, name).clicked() {
                                    new_font = Some(Some(i as u8));
                                }
                            }
                        });
                    if let Some(f) = new_font {
                        self.restyle_sel(|s| s.font = f);
                    }
                }
                let cur_bold = self
                    .sheet
                    .style(&self.selected)
                    .map(|s| s.bold)
                    .unwrap_or(false);
                if ui
                    .selectable_label(cur_bold, egui::RichText::new("B").strong())
                    .on_hover_text("Bold")
                    .clicked()
                {
                    self.restyle_sel(|s| s.bold = !s.bold);
                }
                let cur_italic = self
                    .sheet
                    .style(&self.selected)
                    .map(|s| s.italic)
                    .unwrap_or(false);
                if ui
                    .selectable_label(cur_italic, egui::RichText::new("I").italics())
                    .on_hover_text("Italic")
                    .clicked()
                {
                    self.restyle_sel(|s| s.italic = !s.italic);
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
                        self.restyle_sel(|s| s.text_color = Some(c));
                        Self::remember(&mut self.recent_text, c);
                    } else {
                        self.restyle_sel(|s| s.text_color = None);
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
                        self.restyle_sel(|s| s.fill_color = Some(c));
                        Self::remember(&mut self.recent_fill, c);
                    } else {
                        self.restyle_sel(|s| s.fill_color = None);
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
                        self.restyle_sel(|s| {
                            s.align = if s.align == Some(a) { None } else { Some(a) }
                        });
                    }
                }
                // number-format picker — the value stays raw; only the
                // rendered text changes
                {
                    let cur_nf = self.sheet.style(&self.selected).and_then(|s| s.num_fmt);
                    let mut new_nf: Option<Option<rustsheet::model::NumFmt>> = None;
                    egui::ComboBox::from_id_salt("num_fmt")
                        .width(78.0)
                        .selected_text(
                            cur_nf
                                .map(|f| f.label())
                                .unwrap_or_else(|| "General".into()),
                        )
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(cur_nf.is_none(), "General").clicked() {
                                new_nf = Some(None);
                            }
                            for f in rustsheet::model::NumFmt::PRESETS {
                                if ui.selectable_label(cur_nf == Some(*f), f.label()).clicked() {
                                    new_nf = Some(Some(*f));
                                }
                            }
                        });
                    if let Some(f) = new_nf {
                        self.restyle_sel(|s| s.num_fmt = f);
                    }
                }
                if clear_format_button(ui)
                    .on_hover_text("Clear formatting")
                    .clicked()
                    && !self.busy
                {
                    self.undo.begin_batch();
                    for cell in self.sel_cells() {
                        self.undo.record_style(&mut self.sheet, &cell, None);
                    }
                    self.undo.end_batch();
                    self.dirty = true;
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
                ui.monospace(if self.is_range() {
                    format!("{}:{}", self.sel_anchor, self.selected)
                } else {
                    self.selected.to_string()
                });
                ui.separator();
                let v = self.sheet.value(&self.selected);
                ui.label(match v {
                    Value::Empty => String::new(),
                    _ => v.display_fmt(self.sheet.style(&self.selected)),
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
            // keyboard nav + edit triggers when grid focused conceptually.
            // wants_keyboard_input gates it: typing in the formula bar or a
            // color-popup RGB field must not reach the grid.
            if !self.busy && !self.editing && !ctx.wants_keyboard_input() {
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
                    let cells = self.sel_cells();
                    self.run_job(
                        ctx.clone(),
                        "Recalculating…",
                        move |mut sheet, mut undo| {
                            let mut changed = false;
                            undo.begin_batch();
                            for c in &cells {
                                if undo.record(&mut sheet, c, "") {
                                    changed = true;
                                }
                            }
                            undo.end_batch();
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
                    let anchor = self.selected;
                    // internal paste? shift refs; cut is one-shot
                    let clip = self.clip.clone().filter(|c| c.text == text);
                    if clip.as_ref().is_some_and(|c| c.cut) {
                        self.clip = None;
                    }
                    self.run_job(ctx.clone(), "Pasting…", move |mut sheet, mut undo| {
                        let mut changed = false;
                        undo.begin_batch();
                        for (dr, line) in text.trim_end_matches('\n').split('\n').enumerate() {
                            for (dc, field) in line.split('\t').enumerate() {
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
                        JobDone {
                            sheet: Some(sheet),
                            undo: Some(undo),
                            status: "Pasted".into(),
                            file_path: None,
                            dirty: changed.then_some(true),
                            col_w: None,
                        }
                    });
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

            // grid occupies all remaining space; scrollbars get reserved
            // strips on the right and bottom — cells never paint under them
            let area = ui.available_rect_before_wrap();
            let grid = egui::Rect::from_min_max(area.min, area.max - egui::vec2(SB_W, SB_W));
            self.area = grid;
            let (resp, mut painter) =
                ui.allocate_painter(area.size(), egui::Sense::click_and_drag());
            painter.set_clip_rect(grid);

            // --- scroll ---
            // grid fills the window; consume the wheel wherever the cursor is
            let d = ui.input(|i| i.raw_scroll_delta);
            self.scroll -= d;
            let max_x = (content_w - grid.width()).max(0.0);
            let max_y = (content_h - grid.height()).max(0.0);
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
                let vis_x1 = self.scroll.x + grid.width();
                if sel_x0 < vis_x0 {
                    self.scroll.x -= vis_x0 - sel_x0;
                } else if sel_x1 > vis_x1 {
                    self.scroll.x += sel_x1 - vis_x1;
                }
                let sel_y0 = HEADER_H + self.selected.row as f32 * ROW_H;
                let sel_y1 = sel_y0 + ROW_H;
                let vis_y0 = self.scroll.y + HEADER_H;
                let vis_y1 = self.scroll.y + grid.height();
                if sel_y0 < vis_y0 {
                    self.scroll.y -= vis_y0 - sel_y0;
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
            let htrack = egui::Rect::from_min_max(
                egui::pos2(area.left(), grid.bottom()),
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
            if resp.drag_started() {
                if let Some(p) = resp.interact_pointer_pos() {
                    let ly = p.y - area.top();
                    let lx = p.x - area.left() + off.x;
                    if ly < HEADER_H && lx > HEADER_W {
                        // only an actual boundary drag resizes — a drag
                        // starting mid-header selects the column instead
                        self.resize_col = (0..ncols).find(|&c| (col_x[c + 1] - lx).abs() < 4.0);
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
            // --- fill handle drag: press inside the selected cell's
            // bottom-right square, drag to a target, release to fill ---
            let sel_cell_rect = {
                let sc = self.selected.col as usize;
                if sc < ncols {
                    egui::Rect::from_min_max(
                        to_screen(col_x[sc], HEADER_H + self.selected.row as f32 * ROW_H),
                        to_screen(
                            col_x[sc + 1],
                            HEADER_H + (self.selected.row + 1) as f32 * ROW_H,
                        ),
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
            if resp.drag_started() && self.fill_drag.is_none() {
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
                        if lx > HEADER_W && ly > HEADER_H {
                            let c = (0..ncols)
                                .find(|&c| lx < col_x[c + 1])
                                .unwrap_or(anchor.col as usize)
                                as u32;
                            let r = ((ly - HEADER_H) / ROW_H).max(0.0) as u32;
                            self.fill_drag = Some((anchor, CellRef { col: c, row: r }));
                        }
                    }
                    // preview outline over the would-be fill range
                    if let Some((a, t)) = self.fill_drag {
                        let (c0, c1) = (a.col.min(t.col), a.col.max(t.col));
                        let (r0, r1) = (a.row.min(t.row), a.row.max(t.row));
                        if (c0 as usize) < ncols && (c1 as usize) < ncols {
                            let prev = egui::Rect::from_min_max(
                                to_screen(col_x[c0 as usize], HEADER_H + r0 as f32 * ROW_H),
                                to_screen(
                                    col_x[c1 as usize + 1],
                                    HEADER_H + (r1 + 1) as f32 * ROW_H,
                                ),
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
                    if lx > HEADER_W
                        && ly > HEADER_H
                        && self.resize_col.is_none()
                        && !vtrack.contains(p)
                        && !htrack.contains(p)
                    {
                        if let Some(c) = (0..ncols).find(|&c| lx < col_x[c + 1]) {
                            let cell = CellRef {
                                col: c as u32,
                                row: ((ly - HEADER_H) / ROW_H).max(0.0) as u32,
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
                        if lx > HEADER_W && ly > HEADER_H {
                            if let Some(c) = (0..ncols).find(|&c| lx < col_x[c + 1]) {
                                self.extend_sel(
                                    c as u32,
                                    ((ly - HEADER_H) / ROW_H).max(0.0) as u32,
                                );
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
                grid.max,
            );
            let cell_p = painter.with_clip_rect(cells_band);
            let first_col = (0..ncols).find(|&c| col_x[c + 1] > off.x).unwrap_or(0) as u32;
            let last_col = ((0..ncols)
                .find(|&c| col_x[c] >= off.x + grid.width())
                .unwrap_or(ncols)) as u32;
            let first_row = ((off.y - HEADER_H).max(0.0) / ROW_H) as u32;
            let last_row = (((off.y + grid.height() - HEADER_H).max(0.0) / ROW_H).ceil() as u32)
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
                                _ => (val.display_fmt(style), ui.visuals().text_color()),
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
                            let st = style;
                            let font = self.cell_font(st);
                            let bold = st.map(|s| s.bold).unwrap_or(false)
                                && st.and_then(|s| s.font).is_none();
                            let clipped = cell_p.with_clip_rect(rect.shrink(2.0));
                            clipped.text(pos, align, &text, font.clone(), color);
                            if bold {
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

            // frame around the selected range (anchor..focus), drawn over
            // the grid lines; the active cell's own stroke stays inside it
            if self.is_range() {
                let (c0, c1, r0, r1) = self.sel_range();
                if (c1 as usize) < ncols {
                    let frame = egui::Rect::from_min_max(
                        to_screen(col_x[c0 as usize], HEADER_H + r0 as f32 * ROW_H),
                        to_screen(col_x[c1 as usize + 1], HEADER_H + (r1 + 1) as f32 * ROW_H),
                    );
                    cell_p.rect_stroke(
                        frame,
                        0.0,
                        egui::Stroke::new(1.5, egui::Color32::from_rgb(33, 115, 70)),
                        egui::StrokeKind::Inside,
                    );
                }
            }

            // --- clicks: select / edit ---
            if resp.clicked() {
                if self.suppress_click {
                    self.suppress_click = false;
                } else if let Some(p) = resp.interact_pointer_pos() {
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
                    else if ly > HEADER_H && lx <= HEADER_W && !htrack.contains(p) {
                        let row = ((ly - HEADER_H) / ROW_H).max(0.0) as u32;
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
                    } else if ly <= HEADER_H && lx > HEADER_W {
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
                    } else if ly <= HEADER_H && lx <= HEADER_W {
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
                    self.grid_menu = if ly < HEADER_H && lx > HEADER_W {
                        (0..ncols)
                            .find(|&c| lx < col_x[c + 1])
                            .map(|c| (p, c as u32, false))
                    } else if ly > HEADER_H && lx <= HEADER_W {
                        let row = ((ly - HEADER_H) / ROW_H).max(0.0) as u32;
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
                    egui::FontId::monospace(12.0),
                    hdr_fg,
                );
                painter.rect_stroke(r, 0.0, hdr_line, egui::StrokeKind::Inside);
            }

            // row headers
            for row in 0..VISIBLE_ROWS {
                let y = area.top() + HEADER_H + row as f32 * ROW_H - off.y;
                if y + ROW_H < area.top() + HEADER_H || y > grid.bottom() {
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
                        "Insert/delete rows & columns — right-click a header;",
                        "formula refs shift, deleted refs become #REF!",
                        "Copy/cut/paste now carries cell formatting",
                        "Paste, fill, delete and restyle undo as one step",
                        "Number formats (0, 0.00, %, date) with XLSX round-trip",
                        "Click a row/column header to select the whole line",
                        "Column resize only from a header edge; styled empty",
                        "cells and formats survive XLSX save/load",
                    ] {
                        ui.label(format!("• {line}"));
                    }
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("Main features").strong());
                    for line in [
                        "Virtualized 1M-row × 702-col grid, Excel-style theme",
                        "Formulas: refs, ranges, SUM/AVG/MIN/MAX, comparisons",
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

        // ---- unsaved changes dialog ----
        if self.confirm.is_some() {
            // popup Areas render above the modal window — close them
            ctx.memory_mut(|m| m.close_popup());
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
    eframe::run_native(
        "RustSheet",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([1100.0, 700.0])
                .with_icon(app_icon()),
            ..Default::default()
        },
        Box::new(|cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            let faces = load_system_fonts(&cc.egui_ctx);
            let mut app = SheetApp::default();
            app.font_faces = faces;
            Ok(Box::new(app))
        }),
    )
}
