//! The game's own memory: where its main module is, pattern search over it, and writes.

use std::ffi::c_void;
use std::ptr::null;

use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{
    VirtualProtect, VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE,
    PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY,
};
use windows_sys::Win32::System::ProcessStatus::{GetModuleInformation, MODULEINFO};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// The main module (the game's .exe): base address and size.
pub fn main_module() -> (usize, usize) {
    // SAFETY: the process's own main module and a zeroed out-structure.
    unsafe {
        let module = GetModuleHandleW(null());
        let mut info: MODULEINFO = std::mem::zeroed();
        if GetModuleInformation(GetCurrentProcess(), module, &mut info, std::mem::size_of::<MODULEINFO>() as u32) == 0 {
            return (module as usize, 0);
        }
        (info.lpBaseOfDll as usize, info.SizeOfImage as usize)
    }
}

/// `"48 8B ?? 05"` into bytes, `None` standing for any byte.
pub fn parse_pattern(text: &str) -> Option<Vec<Option<u8>>> {
    let bytes: Option<Vec<_>> = text
        .split_whitespace()
        .map(|t| if t == "?" || t == "??" { Some(None) } else { u8::from_str_radix(t, 16).ok().map(Some) })
        .collect();
    bytes.filter(|b| !b.is_empty() && b.iter().any(Option::is_some))
}

fn matches_at(hay: &[u8], pattern: &[Option<u8>]) -> bool {
    hay.iter().zip(pattern).all(|(h, p)| p.is_none_or(|p| p == *h))
}

/// The first match of `pattern` in a byte slice.
pub fn find_in(hay: &[u8], pattern: &[Option<u8>]) -> Option<usize> {
    if pattern.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - pattern.len()).find(|&i| matches_at(&hay[i..], pattern))
}

fn readable(protect: u32) -> bool {
    protect & (PAGE_GUARD | PAGE_NOACCESS) == 0
        && protect
            & (PAGE_READONLY | PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY)
            != 0
}

/// The first address in `[base, base + size)` matching `pattern`, readable pages only.
/// A match that would cross from one readable region into an unreadable one is not seen.
pub fn find(base: usize, size: usize, pattern: &[Option<u8>]) -> Option<usize> {
    let end = base.checked_add(size)?;
    let mut at = base;
    // Consecutive readable regions are scanned as one run, so a match across them is found.
    let mut run: Option<(usize, usize)> = None;
    while at < end {
        // SAFETY: VirtualQuery only describes memory.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { VirtualQuery(at as *const c_void, &mut info, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
            break;
        }
        let region_end = (info.BaseAddress as usize + info.RegionSize).min(end);
        if info.State == MEM_COMMIT && readable(info.Protect) {
            run = Some(run.map_or((at, region_end), |(s, _)| (s, region_end)));
        } else if let Some((s, e)) = run.take() {
            if let Some(hit) = scan(s, e, pattern) {
                return Some(hit);
            }
        }
        at = region_end;
    }
    run.and_then(|(s, e)| scan(s, e, pattern))
}

fn scan(start: usize, end: usize, pattern: &[Option<u8>]) -> Option<usize> {
    // SAFETY: committed, readable pages of this process, checked by `find`.
    let hay = unsafe { std::slice::from_raw_parts(start as *const u8, end - start) };
    find_in(hay, pattern).map(|i| start + i)
}

/// Writes `bytes` at `address`, lifting the page protection for the write.
pub fn write(address: usize, bytes: &[u8]) -> bool {
    // SAFETY: the caller (a mod) answers for the address; protection is restored after.
    unsafe {
        let mut old = 0u32;
        if VirtualProtect(address as *const c_void, bytes.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), address as *mut u8, bytes.len());
        let mut ignored = 0u32;
        VirtualProtect(address as *const c_void, bytes.len(), old, &mut ignored);
        FlushInstructionCache(GetCurrentProcess(), address as *const c_void, bytes.len());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        assert_eq!(parse_pattern("48 ?? 05"), Some(vec![Some(0x48), None, Some(5)]));
        assert_eq!(parse_pattern("?? ??"), None);
        assert_eq!(parse_pattern("zz"), None);
        let hay = [1, 0x48, 9, 5, 0x48, 7, 5];
        assert_eq!(find_in(&hay, &parse_pattern("48 ? 05").unwrap()), Some(1));
        assert_eq!(find_in(&hay, &parse_pattern("48 07").unwrap()), Some(4));
        assert_eq!(find_in(&hay, &parse_pattern("05 48 07 05").unwrap()), Some(3));
        assert_eq!(find_in(&hay, &parse_pattern("07 05 01").unwrap()), None);
    }

    #[test]
    fn finds_in_own_memory() {
        static MARK: [u8; 8] = [0xde, 0xad, 0x51, 0x7e, 0x55, 0xe2, 0xa0, 0x11];
        let (base, size) = main_module();
        assert!(size > 0);
        let at = find(base, size, &parse_pattern("de ad 51 7e 55 e2 a0 11").unwrap());
        assert_eq!(at, Some(MARK.as_ptr() as usize));
    }
}
