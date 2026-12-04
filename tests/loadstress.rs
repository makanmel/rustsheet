#[test]
fn load_stress() {
    // stress.csv is generated locally and gitignored — skip when absent.
    // Debug builds have much fatter eval frames and overflow the 1GiB
    // recalc stack on the million-deep dependency chain — release only.
    let path = std::path::Path::new("stress.csv");
    if !path.exists() || cfg!(debug_assertions) {
        return;
    }
    let sheet = rustsheet::csv_io::load_file(path).unwrap();
    eprintln!("cells = {}", sheet.iter_cells().count());
}
