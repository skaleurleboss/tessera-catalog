//! Gives dummy-game.exe the synthetic file version 9.9.9.9 (version.rc), so build gates can
//! be tested end to end. Without the Windows SDK's rc.exe the exe simply has no version.
use std::path::PathBuf;
use std::process::Command;

fn rc() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("RC") {
        return Some(p.into());
    }
    let kits = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<_> = std::fs::read_dir(&kits).ok()?.flatten().map(|e| e.path()).collect();
    versions.sort();
    versions.into_iter().rev().map(|v| v.join("x64").join("rc.exe")).find(|p| p.exists())
}

fn main() {
    println!("cargo:rerun-if-changed=version.rc");
    let Some(rc) = rc() else {
        println!("cargo:warning=rc.exe not found: dummy-game.exe gets no file version");
        return;
    };
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("version.res");
    let ok = Command::new(&rc).arg("/nologo").arg("/fo").arg(&out).arg("version.rc").status().is_ok_and(|s| s.success());
    if ok {
        println!("cargo:rustc-link-arg-bins={}", out.display());
    } else {
        println!("cargo:warning=rc.exe failed: dummy-game.exe gets no file version");
    }
}
