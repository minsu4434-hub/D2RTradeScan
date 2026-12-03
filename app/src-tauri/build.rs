fn main() {
    // Prepend workspace `tools/` to PATH so `embed-resource` finds our zero-dependency
    // pure-Rust `tools/windres.exe` (COFF .rsrc compiler for icon + Common Controls v6 manifest).
    let manifest_dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let tools_dir = manifest_dir.join("..").join("..").join("tools");
    if tools_dir.is_dir() {
        let cur_path = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![tools_dir];
        paths.extend(std::env::split_paths(&cur_path));
        if let Ok(joined) = std::env::join_paths(paths) {
            unsafe {
                std::env::set_var("PATH", joined);
            }
        }
    }
    tauri_build::build();
}
