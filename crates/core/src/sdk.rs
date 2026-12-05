//! The SDK's sources, built into Tessera, so a mod builds without Tessera's repository: the
//! Atelier and `tessera new` / `tessera dev` write them beside the mod's project (and rewrite
//! them when this Tessera's SDK differs, so a mod follows the Tessera installed).

use std::fs;
use std::path::Path;

/// Every file of `crates/sdk/src`.
pub const FILES: [(&str, &str); 12] = [
    ("lib.rs", include_str!("../../sdk/src/lib.rs")),
    ("call.rs", include_str!("../../sdk/src/call.rs")),
    ("channel.rs", include_str!("../../sdk/src/channel.rs")),
    ("hook.rs", include_str!("../../sdk/src/hook.rs")),
    ("modkit.rs", include_str!("../../sdk/src/modkit.rs")),
    ("natives.rs", include_str!("../../sdk/src/natives.rs")),
    ("pe.rs", include_str!("../../sdk/src/pe.rs")),
    ("plan.rs", include_str!("../../sdk/src/plan.rs")),
    ("runtime.rs", include_str!("../../sdk/src/runtime.rs")),
    ("settings.rs", include_str!("../../sdk/src/settings.rs")),
    ("signatures.rs", include_str!("../../sdk/src/signatures.rs")),
    ("version.rs", include_str!("../../sdk/src/version.rs")),
];

/// The C header, for mods written in C or C++.
pub const C_HEADER: &str = include_str!("../../../sdk/tessera.h");

/// What a Rust mod compiled to WebAssembly uses (wasm-lib's imports), as `src/tessera.rs`.
pub const WASM_GUEST_RS: &str = include_str!("../../../libs/wasm/dev/tessera.rs");

/// The `windows-sys` a mod may use: the workspace's version and features (the SDK's too).
pub const WINDOWS_SYS: &str = r#"windows-sys = { version = "0.59", features = ["Win32_Foundation", "Win32_Security", "Win32_System_Threading", "Win32_System_LibraryLoader", "Win32_System_Memory", "Win32_System_Diagnostics_Debug", "Win32_System_Diagnostics_ToolHelp", "Win32_System_ProcessStatus", "Win32_System_Kernel", "Win32_System_SystemInformation", "Win32_UI_Input_KeyboardAndMouse", "Win32_UI_WindowsAndMessaging", "Win32_System_Pipes", "Win32_System_IO", "Win32_Storage_FileSystem"] }"#;

/// The SDK crate's `Cargo.toml`.
pub fn cargo_toml() -> String {
    format!("# Written by Tessera {}: rewritten when the SDK changes, do not edit.\n[package]\nname = \"tessera-sdk\"\nversion = \"{}\"\nedition = \"2021\"\n\n[dependencies]\n{WINDOWS_SYS}\n", env!("CARGO_PKG_VERSION"), env!("CARGO_PKG_VERSION"))
}

/// Writes the SDK crate into `dir` (files that already say the same are left alone). True when
/// something was written.
pub fn write(dir: &Path) -> Result<bool, String> {
    let io = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let src = dir.join("src");
    fs::create_dir_all(&src).map_err(|e| io(&src, e))?;
    let mut changed = false;
    let mut put = |path: &Path, text: &str| -> Result<(), String> {
        if fs::read_to_string(path).ok().as_deref() != Some(text) {
            fs::write(path, text).map_err(|e| io(path, e))?;
            changed = true;
        }
        Ok(())
    };
    put(&dir.join("Cargo.toml"), &cargo_toml())?;
    for (name, text) in FILES {
        put(&src.join(name), text)?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every module `lib.rs` declares is in [`FILES`]: a module added to the SDK and not here
    /// would break every mod built outside the repository.
    #[test]
    fn every_module_is_vendored() {
        let lib = FILES[0].1;
        for line in lib.lines() {
            if let Some(m) = line.strip_prefix("pub mod ").and_then(|l| l.strip_suffix(';')) {
                assert!(FILES.iter().any(|(f, _)| *f == format!("{m}.rs")), "{m}.rs is not in sdk::FILES");
            }
        }
        let on_disk = fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../sdk/src")).unwrap().count();
        assert_eq!(on_disk, FILES.len(), "crates/sdk/src has files sdk::FILES does not");
    }

    #[test]
    fn writes_only_what_changed() {
        let dir = std::env::temp_dir().join(format!("tessera-sdk-vendor-{}", std::process::id()));
        assert!(write(&dir).unwrap());
        assert!(!write(&dir).unwrap());
        assert!(dir.join("src").join("hook.rs").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
