//! What a DLL file says about itself: its machine, and the DLLs it imports. Read from the file,
//! nothing loaded: to explain why Windows refused to load a mod (as Ultimate ASI Loader does).

use std::path::{Path, PathBuf};

pub const MACHINE_X64: u16 = 0x8664;
pub const MACHINE_I386: u16 = 0x14c;
pub const MACHINE_ARM64: u16 = 0xAA64;

/// The parts of a PE file looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub machine: u16,
    /// Imported DLL names, as written (delay-loaded ones too).
    pub imports: Vec<String>,
}

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

pub fn read(path: &Path) -> Result<Image, String> {
    let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&b).ok_or_else(|| format!("{}: not a Windows DLL (PE) file", path.display()))
}

pub fn parse(b: &[u8]) -> Option<Image> {
    if b.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(b, 0x3c)? as usize;
    if b.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let machine = u16_at(b, pe + 4)?;
    let sections = u16_at(b, pe + 6)? as usize;
    let opt_size = u16_at(b, pe + 20)? as usize;
    let opt = pe + 24;
    let magic = u16_at(b, opt)?;
    let dirs = match magic {
        0x20b => opt + 112,
        0x10b => opt + 96,
        _ => return None,
    };
    let sect = opt + opt_size;
    // A virtual address to a file offset, through the section table.
    let file = |rva: u32| -> Option<usize> {
        (0..sections).find_map(|i| {
            let s = sect + i * 40;
            let (vsize, va, raw_size, raw) = (u32_at(b, s + 8)?, u32_at(b, s + 12)?, u32_at(b, s + 16)?, u32_at(b, s + 20)?);
            let size = vsize.max(raw_size);
            (rva >= va && rva < va.checked_add(size)?).then(|| (rva - va + raw) as usize)
        })
    };
    let cstr = |o: usize| -> Option<String> {
        let rest = b.get(o..)?;
        let end = rest.iter().position(|&c| c == 0)?;
        Some(String::from_utf8_lossy(&rest[..end]).into_owned())
    };
    let mut imports = Vec::new();
    // Directory 1: imports (20-byte descriptors, name at +12); 13: delay imports (32 bytes, name at +4).
    for (dir, size, name_at) in [(1usize, 20usize, 12usize), (13, 32, 4)] {
        let Some(rva) = u32_at(b, dirs + dir * 8).filter(|&r| r != 0) else { continue };
        let Some(mut o) = file(rva) else { continue };
        for _ in 0..4096 {
            let name = u32_at(b, o + name_at)?;
            if name == 0 {
                break;
            }
            if let Some(n) = file(name).and_then(cstr) {
                if !imports.iter().any(|i: &String| i.eq_ignore_ascii_case(&n)) {
                    imports.push(n);
                }
            }
            o += size;
        }
    }
    Some(Image { machine, imports })
}

pub fn machine_name(m: u16) -> &'static str {
    match m {
        MACHINE_X64 => "64-bit (x64)",
        MACHINE_I386 => "32-bit (x86)",
        MACHINE_ARM64 => "ARM64",
        _ => "another kind of processor",
    }
}

/// Where Windows would find `dll` for a module in `module_dir`: beside it, in the game's own
/// folder, in System32, or on PATH. `None`: nowhere (API sets, `api-ms-win-*`, are always there).
pub fn locate(dll: &str, module_dir: &Path, game_dir: Option<&Path>) -> Option<PathBuf> {
    let lower = dll.to_ascii_lowercase();
    if lower.starts_with("api-ms-win-") || lower.starts_with("ext-ms-") {
        return Some(PathBuf::from(dll));
    }
    let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("System32");
    let mut dirs = vec![module_dir.to_path_buf()];
    dirs.extend(game_dir.map(Path::to_path_buf));
    dirs.push(system);
    dirs.extend(std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default());
    dirs.into_iter().map(|d| d.join(dll)).find(|p| p.is_file())
}

/// Why `dll` would not load, from the file alone: wrong processor, or DLLs it needs that are
/// nowhere to be found. Empty when nothing stands out.
pub fn diagnose(dll: &Path, game_dir: Option<&Path>) -> Vec<String> {
    let image = match read(dll) {
        Ok(i) => i,
        Err(e) => return vec![e],
    };
    let mut out = Vec::new();
    if image.machine != MACHINE_X64 {
        out.push(format!("it is built for {}, the game is 64-bit (x64): build it for x86_64", machine_name(image.machine)));
    }
    let dir = dll.parent().unwrap_or(Path::new("."));
    let missing: Vec<&str> = image.imports.iter().filter(|i| locate(i, dir, game_dir).is_none()).map(String::as_str).collect();
    if !missing.is_empty() {
        let hint = if missing.iter().any(|m| m.to_ascii_lowercase().starts_with("vcruntime") || m.to_ascii_lowercase().starts_with("msvcp")) {
            " (the Microsoft Visual C++ Redistributable x64 provides vcruntime/msvcp)"
        } else {
            " (put it beside the mod's DLL)"
        };
        out.push(format!("it needs {}, found neither beside it, in the game's folder nor in Windows{hint}", missing.join(", ")));
    }
    out
}

/// The text Windows gives for an error code.
pub fn error_text(code: u32) -> String {
    use windows_sys::Win32::System::Diagnostics::Debug::{FormatMessageW, FORMAT_MESSAGE_FROM_SYSTEM, FORMAT_MESSAGE_IGNORE_INSERTS};
    let mut buf = [0u16; 512];
    // SAFETY: the buffer and its length match; no inserts are read.
    let n = unsafe { FormatMessageW(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, std::ptr::null(), code, 0, buf.as_mut_ptr(), buf.len() as u32, std::ptr::null()) };
    String::from_utf16_lossy(&buf[..n as usize]).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_system_dlls() {
        let sys = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()));
        let v = read(&sys.join("System32").join("version.dll")).unwrap();
        assert_eq!(v.machine, MACHINE_X64);
        assert!(v.imports.iter().any(|i| i.to_ascii_lowercase().starts_with("api-ms-win") || i.eq_ignore_ascii_case("kernel32.dll")), "{:?}", v.imports);
        let old = read(&sys.join("SysWOW64").join("version.dll")).unwrap();
        assert_eq!(old.machine, MACHINE_I386);
        assert!(diagnose(&sys.join("SysWOW64").join("version.dll"), None)[0].contains("32-bit"));
        assert!(diagnose(&sys.join("System32").join("version.dll"), None).is_empty());
        assert!(parse(b"MZ not really").is_none());
    }

    #[test]
    fn missing_imports() {
        // A copy of a real DLL whose import name is changed to one that exists nowhere.
        let sys = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()));
        let mut b = std::fs::read(sys.join("System32").join("version.dll")).unwrap();
        let first = parse(&b).unwrap().imports[0].clone();
        let at = b.windows(first.len()).position(|w| w == first.as_bytes()).unwrap();
        let fake = "q".repeat(first.len() - 4) + ".dll";
        b[at..at + first.len()].copy_from_slice(fake.as_bytes());
        let dir = std::env::temp_dir().join(format!("tessera-pe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("m.dll"), &b).unwrap();
        let d = diagnose(&dir.join("m.dll"), None);
        assert!(d.iter().any(|l| l.contains(&fake)), "{d:?}");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(error_text(126).len() > 5);
    }
}
