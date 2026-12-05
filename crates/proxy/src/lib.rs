//! `version.dll` for a game's folder, as MelonLoader, BepInEx and UE4SS do it: Windows finds a
//! DLL the game imports in the game's own folder before System32, so it loads this one into the
//! game at its start, with no injection and no administrator rights. Every function of the real
//! `version.dll` is passed on to it; on loading, Tessera's host is loaded too.
//!
//! `tessera-proxy.txt` beside it (written by `tessera proxy install`) says where the host is
//! (`host = ...`) and its session file for this game (`session = ...`). Without that file, or
//! with `off = 1` in it, nothing but the forwarding happens.

// Every `unsafe extern` here is called by Windows or by the game, with the real version.dll's
// contract: there is no Rust caller to document a safety section for.
#![allow(clippy::missing_safety_doc)]

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HMODULE, TRUE};
use windows_sys::Win32::System::LibraryLoader::{DisableThreadLibraryCalls, GetModuleFileNameW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Threading::CreateThread;

static REAL: AtomicUsize = AtomicUsize::new(0);
static SELF_PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The real version.dll, from System32.
fn real() -> HMODULE {
    let m = REAL.load(Ordering::SeqCst);
    if m != 0 {
        return m as HMODULE;
    }
    let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32").join("version.dll");
    // SAFETY: a NUL-terminated full path.
    let h = unsafe { LoadLibraryW(wide(&system.to_string_lossy()).as_ptr()) };
    REAL.store(h as usize, Ordering::SeqCst);
    h
}

/// Marks this DLL as Tessera's, so `tessera proxy` never takes another program's version.dll
/// for its own.
#[no_mangle]
pub extern "C" fn tessera_proxy() -> u32 {
    1
}

// Every export takes up to eight integer or pointer arguments and returns one: on x64, passing
// eight along is right for any of them (the extra ones are never read by the real function).
macro_rules! forward {
    ($($name:ident),* $(,)?) => {$(
        #[no_mangle]
        pub unsafe extern "system" fn $name(a0: usize, a1: usize, a2: usize, a3: usize, a4: usize, a5: usize, a6: usize, a7: usize) -> usize {
            static ADDR: AtomicUsize = AtomicUsize::new(0);
            let mut p = ADDR.load(Ordering::Relaxed);
            if p == 0 {
                match GetProcAddress(real(), concat!(stringify!($name), "\0").as_ptr()) {
                    Some(func) => p = func as usize,
                    None => return 0,
                }
                ADDR.store(p, Ordering::Relaxed);
            }
            let target: unsafe extern "system" fn(usize, usize, usize, usize, usize, usize, usize, usize) -> usize = std::mem::transmute(p);
            target(a0, a1, a2, a3, a4, a5, a6, a7)
        }
    )*};
}

forward!(
    GetFileVersionInfoA,
    GetFileVersionInfoW,
    GetFileVersionInfoExA,
    GetFileVersionInfoExW,
    GetFileVersionInfoSizeA,
    GetFileVersionInfoSizeW,
    GetFileVersionInfoSizeExA,
    GetFileVersionInfoSizeExW,
    GetFileVersionInfoByHandle,
    VerFindFileA,
    VerFindFileW,
    VerInstallFileA,
    VerInstallFileW,
    VerLanguageNameA,
    VerLanguageNameW,
    VerQueryValueA,
    VerQueryValueW,
);

fn settings(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let text = std::fs::read_to_string(dir.join("tessera-proxy.txt")).ok()?;
    let mut host = None;
    let mut session = None;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let Some((k, v)) = line.split_once('=') else { continue };
        match k.trim() {
            "host" => host = Some(PathBuf::from(v.trim())),
            "session" => session = Some(PathBuf::from(v.trim())),
            "off" if v.trim() == "1" => return None,
            _ => {}
        }
    }
    Some((host?, session?))
}

unsafe extern "system" fn load_host(_: *mut c_void) -> u32 {
    let Some(dir) = SELF_PATH.get().and_then(|p| p.parent()) else { return 0 };
    let Some((host, session)) = settings(dir) else { return 0 };
    if !host.is_file() {
        return 0;
    }
    std::env::set_var("TESSERA_SESSION", &session);
    LoadLibraryW(wide(&host.to_string_lossy()).as_ptr());
    0
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(module: HMODULE, reason: u32, _: *mut c_void) -> BOOL {
    if reason == 1 {
        DisableThreadLibraryCalls(module);
        let mut buf = [0u16; 1024];
        let n = GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) as usize;
        let _ = SELF_PATH.set(PathBuf::from(String::from_utf16_lossy(&buf[..n])));
        // Loading under the loader lock is not allowed: a thread of its own, which runs once
        // the game's start-up loading is done.
        let t = CreateThread(null(), 0, Some(load_host), null(), 0, null_mut());
        if !t.is_null() {
            CloseHandle(t);
        }
    }
    TRUE
}
