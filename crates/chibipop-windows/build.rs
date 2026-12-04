//! This script links the committed Windows resource.
//! The resource supplies the executable icon and the application manifest.
//! The manifest requests Common Controls v6.
//!
//! **The project keeps the `.res` file in the repository.** This script does not
//! compile the resource. A build script that invokes `rc.exe` would require every
//! build to locate a Windows SDK. The project has no build dependencies.
//! Regenerate the file when `assets/chibipop.ico` or
//! `assets/chibipop.manifest` changes. Use **PowerShell** for this task.
//! MSYS2 changes the `/flag` arguments for `rc.exe` when you run the command from
//! git-bash:
//!
//! ```powershell
//! $rc = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Recurse -Filter rc.exe |
//!       Where-Object { $_.FullName -like "*x64*" } | Select-Object -Last 1
//! Push-Location assets; & $rc.FullName /nologo /fo chibipop.res chibipop.rc; Pop-Location
//! ```
//!
//! Cargo does not need a `build = "build.rs"` key in `Cargo.toml`.
//! Cargo compiles and runs `build.rs` in the package root by convention.
fn main() {
    #[cfg(windows)]
    {
        let dist_dir = std::path::Path::new("ui/dist");
        let index = dist_dir.join("index.html");
        if !index.exists() {
            let _ = std::fs::create_dir_all(dist_dir);
            let _ = std::fs::write(
                &index,
                "<!doctype html><html><head><meta charset=\"utf-8\"></head><body></body></html>\n",
            );
        }
        let dir = std::env::var("CARGO_MANIFEST_DIR").expect("cargo always sets this");
        println!("cargo:rerun-if-changed={dir}/assets/chibipop.res");
        println!("cargo:rerun-if-changed={dir}/assets/chibipop.manifest");
        println!("cargo:rustc-link-arg-bins={dir}/assets/chibipop.res");
        let attrs = tauri_build::Attributes::new()
            .windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest());
        tauri_build::try_build(attrs).expect("failed to run tauri-build");
    }
    #[cfg(not(windows))]
    {
        let dir = std::env::var("CARGO_MANIFEST_DIR").expect("cargo always sets this");
        println!("cargo:rerun-if-changed={dir}/assets/chibipop.res");
        println!("cargo:rerun-if-changed={dir}/assets/chibipop.manifest");
        println!("cargo:rustc-link-arg-bins={dir}/assets/chibipop.res");
    }
}
