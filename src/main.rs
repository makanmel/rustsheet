// release exe = pure GUI app (no console window); debug builds keep
// stderr visible for panics/log output
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod ui;

fn main() -> eframe::Result<()> {
    app::run()
}
