//! The ban guard: while mods are loaded, an anti-cheat process starting (the player went
//! online, or the launcher started it) closes the game at once, before it can scan it.

use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

fn running() -> Vec<String> {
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
            out.push(String::from_utf16_lossy(&e.szExeFile[..len]));
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

/// The first of `blockers` running now.
pub fn found(blockers: &[String]) -> Option<String> {
    let names = running();
    blockers.iter().find(|b| names.iter().any(|n| n.eq_ignore_ascii_case(b))).cloned()
}

/// Watches for `blockers` twice a second for the life of the game; closes it when one shows.
pub fn watch(blockers: Vec<String>, log: impl Fn(&str)) -> ! {
    loop {
        if let Some(b) = found(&blockers) {
            log(&format!("{b} started while mods are loaded: the game is closed now (anti-cheat ban guard)"));
            // SAFETY: ends this process, on purpose.
            unsafe { TerminateProcess(GetCurrentProcess(), 0xBA11) };
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}
