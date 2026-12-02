#[cfg(windows)]
fn main() {
    let dist_dir = std::path::Path::new("ui/dist");
    let index = dist_dir.join("index.html");
    if !index.exists() {
        let _ = std::fs::create_dir_all(dist_dir);
        let _ = std::fs::write(
            &index,
            "<!doctype html><html><head><meta charset=\"utf-8\"></head><body></body></html>\n",
        );
    }
    tauri_build::build();
}

#[cfg(not(windows))]
fn main() {}
