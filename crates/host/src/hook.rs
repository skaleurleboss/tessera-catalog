//! `load_at = <dll>!<function>`: the mods load the first time the game's own code calls that
//! imported function, as Unity Doorstop and Ultimate ASI Loader time their loading. Useful
//! when the host is in the game before its code runs (`launch = suspended`, or the proxy DLL);
//! injected late, the function has usually been called already and the mods load at once.
//!
//! The game's import table entry is pointed at a small thunk: it saves the call's arguments,
//! tells the host's thread to load the mods, waits for it, puts the entry back, and goes on
//! into the real function with the arguments untouched.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::Memory::{VirtualProtect, PAGE_READWRITE};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};

/// The real function, jumped to by the thunk.
#[no_mangle]
static TESSERA_HOOK_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static SLOT: AtomicUsize = AtomicUsize::new(0);
static FIRED: AtomicBool = AtomicBool::new(false);
static FIRE: AtomicUsize = AtomicUsize::new(0);
static DONE: AtomicUsize = AtomicUsize::new(0);

std::arch::global_asm!(
    ".globl tessera_hook_thunk",
    "tessera_hook_thunk:",
    // 8 (return address) + 0x88 keeps the stack 16-byte aligned for the call; 0x20 of shadow
    // space, then the four integer and four float argument registers.
    "sub rsp, 0x88",
    "mov [rsp+0x20], rcx",
    "mov [rsp+0x28], rdx",
    "mov [rsp+0x30], r8",
    "mov [rsp+0x38], r9",
    "movups [rsp+0x40], xmm0",
    "movups [rsp+0x50], xmm1",
    "movups [rsp+0x60], xmm2",
    "movups [rsp+0x70], xmm3",
    "call {fired}",
    "mov rcx, [rsp+0x20]",
    "mov rdx, [rsp+0x28]",
    "mov r8, [rsp+0x30]",
    "mov r9, [rsp+0x38]",
    "movups xmm0, [rsp+0x40]",
    "movups xmm1, [rsp+0x50]",
    "movups xmm2, [rsp+0x60]",
    "movups xmm3, [rsp+0x70]",
    "add rsp, 0x88",
    "jmp qword ptr [rip + {original}]",
    fired = sym hook_fired,
    original = sym TESSERA_HOOK_ORIGINAL,
);

extern "C" {
    fn tessera_hook_thunk();
}

/// Run on the game's thread by the thunk, the first time only: the host loads the mods
/// meanwhile, and this thread waits (30 s at most).
extern "C" fn hook_fired() {
    if FIRED.swap(true, Ordering::SeqCst) {
        return;
    }
    unpatch();
    // SAFETY: events created by `arm`, never closed.
    unsafe {
        SetEvent(FIRE.load(Ordering::SeqCst) as HANDLE);
        WaitForSingleObject(DONE.load(Ordering::SeqCst) as HANDLE, 30_000);
    }
}

fn write_slot(slot: usize, value: usize) -> bool {
    let mut old = 0u32;
    // SAFETY: `slot` is an entry of the main module's import table, found by `find_slot`.
    unsafe {
        if VirtualProtect(slot as *const _, 8, PAGE_READWRITE, &mut old) == 0 {
            return false;
        }
        std::ptr::write_volatile(slot as *mut usize, value);
        VirtualProtect(slot as *const _, 8, old, &mut old);
    }
    true
}

fn unpatch() {
    let slot = SLOT.swap(0, Ordering::SeqCst);
    if slot != 0 {
        write_slot(slot, TESSERA_HOOK_ORIGINAL.load(Ordering::SeqCst));
    }
}

/// The address of the import table entry for `dll!function` in the module at `base`.
///
/// # Safety
/// `base` must be a module mapped in this process.
pub unsafe fn find_slot(base: usize, dll: &str, function: &str) -> Option<usize> {
    tessera_sdk::hook::import_slot(base, dll, function)
}

/// Splits `kernel32.dll!GetSystemTimeAsFileTime`.
pub fn parse(spec: &str) -> Result<(String, String), String> {
    match spec.trim().split_once('!') {
        Some((d, f)) if !d.trim().is_empty() && !f.trim().is_empty() => Ok((d.trim().to_string(), f.trim().to_string())),
        _ => Err(format!("load_at = {spec:?}: write <dll>!<function>, such as kernel32.dll!GetSystemTimeAsFileTime")),
    }
}

/// Points the main module's import of `spec` at the thunk. Returns the event set when the game
/// first calls it; call [`done`] once the mods are loaded.
///
/// # Safety
/// `base` must be the main module of this process.
pub unsafe fn arm(base: usize, spec: &str) -> Result<HANDLE, String> {
    let (dll, function) = parse(spec)?;
    let slot = find_slot(base, &dll, &function).ok_or_else(|| format!("the game's executable does not import {function} from {dll}"))?;
    let fire = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
    let done = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
    if fire.is_null() || done.is_null() {
        return Err("CreateEvent failed".into());
    }
    FIRE.store(fire as usize, Ordering::SeqCst);
    DONE.store(done as usize, Ordering::SeqCst);
    TESSERA_HOOK_ORIGINAL.store(std::ptr::read_volatile(slot as *const usize), Ordering::SeqCst);
    SLOT.store(slot, Ordering::SeqCst);
    if !write_slot(slot, tessera_hook_thunk as *const () as usize) {
        SLOT.store(0, Ordering::SeqCst);
        return Err("the import table could not be written".into());
    }
    Ok(fire)
}

/// The mods are in: the game's waiting thread goes on. If the function was never called, the
/// entry is put back.
pub fn done() {
    FIRED.store(true, Ordering::SeqCst);
    unpatch();
    let d = DONE.load(Ordering::SeqCst);
    if d != 0 {
        // SAFETY: the event created by `arm`.
        unsafe { SetEvent(d as HANDLE) };
    }
}
