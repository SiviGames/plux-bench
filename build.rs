//! Puts the manifest, the icon and the version information into the .exe,
//! with the resource compiler that comes with the toolchain.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let script = out.join("plux-bench.rc");
    fs::write(&script, resource_script()).unwrap();

    let (mut compiler, result) = if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let Some(rc) = find_rc() else {
            if cfg!(windows) {
                panic!("rc.exe not found: install the Windows SDK");
            }
            // Only `cargo check` gets here: there is no MSVC linker either.
            println!("cargo:warning=no rc.exe on this system, the .exe gets no resources");
            return;
        };
        let result = out.join("plux-bench.res");
        let mut c = Command::new(rc);
        c.arg("/nologo").arg("/fo").arg(&result).arg(&script);
        (c, result)
    } else {
        let result = out.join("plux-bench.o");
        let tool = if cfg!(windows) {
            "windres"
        } else {
            "x86_64-w64-mingw32-windres"
        };
        let mut c = Command::new(tool);
        c.arg(&script).arg("-O").arg("coff").arg("-o").arg(&result);
        (c, result)
    };
    let status = compiler
        .status()
        .unwrap_or_else(|e| panic!("cannot run {compiler:?}: {e}"));
    assert!(status.success(), "{compiler:?} failed");
    println!("cargo:rustc-link-arg-bins={}", result.display());
}

fn resource_script() -> String {
    let assets = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets");
    let path = |name: &str| assets.join(name).display().to_string().replace('\\', "/");
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let part = |n: &str| env::var(format!("CARGO_PKG_VERSION_{n}")).unwrap();
    let numbers = [part("MAJOR"), part("MINOR"), part("PATCH"), "0".into()].join(",");
    // 1 24 = the manifest resource of an .exe; 0409 04B0 = English, Unicode.
    format!(
        r#"1 24 "{manifest}"
1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "SiviGames"
      VALUE "FileDescription", "plux-bench"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "plux-bench"
      VALUE "LegalCopyright", "MIT OR Apache-2.0"
      VALUE "OriginalFilename", "plux-bench.exe"
      VALUE "ProductName", "plux-bench"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 0x04B0
  END
END
"#,
        manifest = path("plux-bench.manifest"),
        icon = path("plux-bench.ico"),
    )
}

/// The newest x64 `rc.exe` of the installed Windows SDKs.
fn find_rc() -> Option<PathBuf> {
    let program_files = env::var_os("ProgramFiles(x86)")?;
    let bin = Path::new(&program_files).join("Windows Kits/10/bin");
    let mut found: Vec<PathBuf> = fs::read_dir(bin)
        .ok()?
        .flatten()
        .map(|e| e.path().join("x64/rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    found.sort();
    found.pop()
}
