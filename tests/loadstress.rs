#[test]
fn load_stress() {
    // stress.csv is generated locally and gitignored — skip when absent
    let path = std::path::Path::new("stress.csv");
    if !path.exists() {
        return;
    }
    let sheet = rustsheet::csv_io::load_file(path).unwrap();
    eprintln!("cells = {}", sheet.iter_cells().count());
}
