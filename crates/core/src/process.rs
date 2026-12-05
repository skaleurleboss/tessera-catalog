//! The processes running now.

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};

pub struct Running {
    pub pid: u32,
    pub name: String,
}

pub fn list() -> Vec<Running> {
    let mut out = Vec::new();
    // SAFETY: a snapshot handle closed below; the entry's size is set before each call.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            out.push(Running { pid: e.th32ProcessID, name: String::from_utf16_lossy(&e.szExeFile[..len]) });
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

use std::path::Path;

use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{Module32FirstW, Module32NextW, MODULEENTRY32W, TH32CS_SNAPMODULE};
use windows_sys::Win32::System::SystemInformation::IMAGE_FILE_MACHINE_UNKNOWN;
use windows_sys::Win32::System::Threading::{IsWow64Process2, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible};

/// Whether a running process is 64-bit: `Some(false)` for a 32-bit one (WOW64), `None` when
/// it cannot be told (gone, or access refused).
pub fn is_64_bit(pid: u32) -> Option<bool> {
    // SAFETY: the handle is closed below; the out-parameters live on the stack.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let (mut process, mut native) = (0u16, 0u16);
        let ok = IsWow64Process2(h, &mut process, &mut native);
        CloseHandle(h);
        // UNKNOWN: not under WOW64, so the process has the system's own width (64-bit here,
        // since this program is built for x64 only).
        (ok != 0).then_some(process == IMAGE_FILE_MACHINE_UNKNOWN)
    }
}

/// The width an executable file is built for, from its PE header: 64, 32, or `None` when it
/// is not a PE file Tessera knows (ARM64 included).
pub fn image_bits(exe: &Path) -> Option<u32> {
    use std::io::Read;
    let mut head = vec![0u8; 4096];
    let n = std::fs::File::open(exe).ok()?.read(&mut head).ok()?;
    head.truncate(n);
    if head.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32::from_le_bytes(head.get(0x3c..0x40)?.try_into().ok()?) as usize;
    if head.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    match u16::from_le_bytes(head.get(pe + 4..pe + 6)?.try_into().ok()?) {
        0x8664 => Some(64),
        0x014c => Some(32),
        _ => None,
    }
}

/// The file names of the modules loaded in a process, lowercase. Empty when they cannot be
/// read: access refused, or a process still starting (Windows answers ERROR_PARTIAL_COPY then).
pub fn modules(pid: u32) -> Vec<String> {
    let mut out = Vec::new();
    // SAFETY: a snapshot handle closed below; the entry's size is set before each call.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: MODULEENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<MODULEENTRY32W>() as u32;
        let mut ok = Module32FirstW(snap, &mut e);
        while ok != 0 {
            let len = e.szModule.iter().position(|&c| c == 0).unwrap_or(e.szModule.len());
            out.push(String::from_utf16_lossy(&e.szModule[..len]).to_ascii_lowercase());
            ok = Module32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

/// The modules a game loads to draw: once one is in, its renderer is being set up.
pub const GRAPHICS: &[&str] = &["d3d9.dll", "d3d10.dll", "d3d10_1.dll", "d3d11.dll", "d3d12.dll", "vulkan-1.dll", "opengl32.dll"];

/// The first graphics module loaded in the process, if any.
pub fn graphics_module(pid: u32) -> Option<String> {
    modules(pid).into_iter().find(|m| GRAPHICS.contains(&m.as_str()))
}

/// Whether the process has a visible window with a title.
pub fn has_window(pid: u32) -> bool {
    struct Search {
        pid: u32,
        found: bool,
    }
    unsafe extern "system" fn each(hwnd: HWND, data: LPARAM) -> BOOL {
        let s = &mut *(data as *mut Search);
        let mut owner = 0u32;
        GetWindowThreadProcessId(hwnd, &mut owner);
        if owner == s.pid && IsWindowVisible(hwnd) != 0 && GetWindowTextLengthW(hwnd) > 0 {
            s.found = true;
            return 0;
        }
        1
    }
    let mut s = Search { pid, found: false };
    // SAFETY: the callback only runs during this call, while `s` lives.
    unsafe { EnumWindows(Some(each), &mut s as *mut Search as LPARAM) };
    s.found
}

/// When a game counts as ready for its mods.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Ready {
    /// A visible window with a title, and a graphics module loaded (the default).
    #[default]
    Graphics,
    /// A visible window with a title.
    Window,
    /// As soon as the process exists (after the delay).
    None,
}

impl Ready {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim() {
            "" | "graphics" => Ok(Ready::Graphics),
            "window" => Ok(Ready::Window),
            "none" => Ok(Ready::None),
            other => Err(format!("ready must be graphics, window or none, not {other}")),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Ready::Graphics => "graphics",
            Ready::Window => "window",
            Ready::None => "none",
        }
    }

    /// What the process still lacks, or `None` once it is ready.
    pub fn missing(self, pid: u32) -> Option<&'static str> {
        match self {
            Ready::None => None,
            _ if !has_window(pid) => Some("window"),
            Ready::Graphics if graphics_module(pid).is_none() => Some("graphics module (Direct3D, Vulkan or OpenGL)"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process() {
        let me = std::process::id();
        assert_eq!(is_64_bit(me), Some(true));
        let exe = std::env::current_exe().unwrap();
        assert_eq!(image_bits(&exe), Some(64));
        assert!(modules(me).iter().any(|m| m == "kernel32.dll"), "{:?}", modules(me));
        // A test runner has no window and draws nothing.
        assert_eq!(Ready::Graphics.missing(me), Some("window"));
        assert_eq!(Ready::None.missing(me), None);
        assert_eq!(is_64_bit(u32::MAX - 3), None);
    }

    #[test]
    fn a_32_bit_executable() {
        // Windows ships 32-bit programs in SysWOW64.
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
        assert_eq!(image_bits(&Path::new(&windir).join("SysWOW64").join("notepad.exe")), Some(32));
        assert_eq!(image_bits(Path::new("Cargo.toml")), None);
    }

    #[test]
    fn ready_names() {
        for r in [Ready::Graphics, Ready::Window, Ready::None] {
            assert_eq!(Ready::parse(r.name()), Ok(r));
        }
        assert_eq!(Ready::parse(""), Ok(Ready::Graphics));
        assert!(Ready::parse("soon").is_err());
    }
}
