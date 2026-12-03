#[test]
fn probe() {
    use eframe::egui;
    let defs = egui::FontDefinitions::default();
    let fonts = egui::epaint::text::Fonts::new(1.0, 2048, defs);
    let g = fonts.layout_no_wrap(
        "fa9F5A381cDc1fF".to_string(),
        egui::FontId::monospace(12.0),
        egui::Color32::BLACK,
    );
    eprintln!("15-char id width = {}", g.size().x);
    let g2 = fonts.layout_no_wrap(
        "MMMMMMMMMM".to_string(),
        egui::FontId::monospace(12.0),
        egui::Color32::BLACK,
    );
    eprintln!("M*10 = {}", g2.size().x);
}
