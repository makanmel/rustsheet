//! Toolbar icon buttons backed by the Phosphor icon font (registered as a
//! fallback for proportional text in `app::run`), replacing the old
//! `assets/*.png` rasters. Glyphs scale with HiDPI text sizing and take
//! their color from `ui.visuals()`, so light/dark themes just work; a
//! disabled `Ui` greys them automatically.

use eframe::egui;

/// Actions rendered as icon-only toolbar buttons. The tooltip/behaviour
/// stays at the call site — this only owns the glyph choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarAction {
    Open,
    Save,
    SaveAs,
    Export,
    Undo,
    Redo,
}

impl ToolbarAction {
    fn glyph(self) -> &'static str {
        match self {
            Self::Open => egui_phosphor::regular::FOLDER_OPEN,
            Self::Save => egui_phosphor::regular::FLOPPY_DISK,
            Self::SaveAs => egui_phosphor::regular::FLOPPY_DISK_BACK,
            Self::Export => egui_phosphor::regular::EXPORT,
            Self::Undo => egui_phosphor::regular::ARROW_COUNTER_CLOCKWISE,
            Self::Redo => egui_phosphor::regular::ARROW_CLOCKWISE,
        }
    }
}

/// A toolbar icon button for `action`. Same chrome as a plain
/// `egui::Button` (hover frame, no explicit tint) sized to the old
/// 20px raster footprint; wrap in `add_enabled_ui` to grey it out.
pub fn icon_button(ui: &mut egui::Ui, action: ToolbarAction) -> egui::Response {
    ui.add(egui::Button::new(
        egui::RichText::new(action.glyph())
            .size(20.0)
            .color(ui.visuals().text_color()),
    ))
}
