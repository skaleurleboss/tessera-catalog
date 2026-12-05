//! Hooks: the game calls a mod's function (the detour) in place of one of its own, and the mod
//! can still call the game's (the original).
//!
//! Three kinds, from the least intrusive:
//! - [`Hook::slot`] / [`Hook::vtable`]: a function pointer kept in data (a vtable entry, a
//!   callback, a native table) is swapped. No code is touched.
//! - [`Hook::import`]: a module's import table entry for `dll!function` (data too).
//! - [`Hook::inline`]: the first instruction(s) of a function become a jump to the detour; the
//!   instructions overwritten are copied into a trampoline, which is the original.
//!
//! Inline hooks copy only instructions this module decodes for sure. Anything else (AVX, a
//! jump back into the bytes being overwritten, a function shorter than the jump) makes the
//! hook refuse, with the bytes in the message, instead of guessing. Not checked, and not
//! checkable from here: code elsewhere jumping into the first five bytes of the function.
//! While the bytes are written the process's other threads are paused, and none may be
//! inside them (as MinHook does).
//!
//! A detour is an `extern "C"` (or `"system"`) function: a panic in it ends the game, so its
//! body belongs in [`crate::modkit::guard`]. Dropping a [`Hook`] leaves it installed; take it
//! off with [`Hook::remove`] (a mod made with [`crate::mod_main!`] has its hooks taken off when
//! it is unloaded).

use std::ffi::CStr;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::Debug::{FlushInstructionCache, GetThreadContext, CONTEXT};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32};
use windows_sys::Win32::System::Memory::{
    VirtualAlloc, VirtualProtect, VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, MEM_FREE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_PROTECTION_FLAGS,
    PAGE_READWRITE,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT, THREAD_SUSPEND_RESUME};

/// The bytes an inline hook writes at the target: `jmp rel32`.
const PATCH: usize = 5;
/// Where the copied instructions start in a hook's page; before them, the jump to the detour.
const TRAMPOLINE_AT: usize = 16;

/// A hook in place (or taken off).
#[derive(Debug)]
pub struct Hook {
    kind: Kind,
    detour: usize,
    original: usize,
    active: bool,
}

#[derive(Debug)]
enum Kind {
    /// `target`'s first bytes, `saved` before the jump was written over them.
    Inline { target: usize, saved: Vec<u8>, patch: [u8; PATCH] },
    /// A pointer at `address`.
    Slot { address: usize },
}

impl Hook {
    /// The function the detour stands in for: the trampoline (inline) or the pointer that was
    /// in the slot. Call it to run the game's own code.
    pub fn original(&self) -> usize {
        self.original
    }

    /// [`Hook::original`] as a function type, e.g. `unsafe extern "C" fn(u64) -> u64`.
    ///
    /// # Safety
    /// `F` must be a function pointer type matching the hooked function.
    pub unsafe fn original_as<F: Copy>(&self) -> F {
        assert_eq!(std::mem::size_of::<F>(), std::mem::size_of::<usize>(), "original_as: F must be a function pointer");
        std::mem::transmute_copy(&self.original)
    }

    /// The function (inline) or the slot's address.
    pub fn target(&self) -> usize {
        match self.kind {
            Kind::Inline { target, .. } => target,
            Kind::Slot { address } => address,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Swaps the function pointer at `address` for `detour`.
    ///
    /// # Safety
    /// `address` must hold a function pointer the game calls, of `detour`'s type.
    pub unsafe fn slot(address: usize, detour: usize) -> Result<Hook, String> {
        if address == 0 || address % 8 != 0 {
            return Err(format!("slot {address:#x}: not an aligned address"));
        }
        let old = std::ptr::read_volatile(address as *const usize);
        swap_slot(address, old, detour)?;
        Ok(Hook { kind: Kind::Slot { address }, detour, original: old, active: true })
    }

    /// Swaps entry `index` of the vtable of the object at `object`.
    ///
    /// # Safety
    /// `object` must be a live C++ object whose vtable has that entry; every object of its class
    /// shares the vtable, so all of them are hooked.
    pub unsafe fn vtable(object: usize, index: usize, detour: usize) -> Result<Hook, String> {
        if object == 0 {
            return Err("vtable: null object".into());
        }
        let table = std::ptr::read_volatile(object as *const usize);
        Hook::slot(table + index * 8, detour)
    }

    /// Swaps the import table entry for `dll!function` of the module at `module` (the game's
    /// main module: [`crate::Api::module`]).
    ///
    /// # Safety
    /// `module` must be mapped in this process; `detour` of the imported function's type.
    pub unsafe fn import(module: usize, dll: &str, function: &str, detour: usize) -> Result<Hook, String> {
        let slot = import_slot(module, dll, function).ok_or_else(|| format!("{dll}!{function} is not imported by the module at {module:#x} (by name)"))?;
        Hook::slot(slot, detour)
    }

    /// Writes a jump to `detour` over the start of the function at `target`.
    ///
    /// # Safety
    /// `target` must be the start of a function, `detour` a function of the same type.
    pub unsafe fn inline(target: usize, detour: usize) -> Result<Hook, String> {
        if target == 0 || detour == 0 {
            return Err("inline hook: null address".into());
        }
        // What will be copied: whole instructions, at least PATCH bytes.
        let code = std::slice::from_raw_parts(target as *const u8, 32);
        let mut insns = Vec::new();
        let mut len = 0;
        while len < PATCH {
            let insn = decode(&code[len..]).map_err(|e| format!("inline hook at {target:#x}: {e} (bytes {})", hex(&code[len..(len + 12).min(code.len())])))?;
            len += insn.len;
            if insn.ends && len < PATCH {
                return Err(format!("inline hook at {target:#x}: the function is shorter than the {PATCH}-byte jump (bytes {})", hex(&code[..len])));
            }
            insns.push(insn);
        }
        let page = alloc_near(target).ok_or_else(|| format!("inline hook at {target:#x}: no free memory within 2 GB of it for the trampoline"))?;
        // The page: a jump to the detour, then the copied instructions and a jump back.
        let mut tramp = Vec::with_capacity(64);
        let mut old_ip = target;
        for insn in &insns {
            let new_ip = page + TRAMPOLINE_AT + tramp.len();
            relocate(insn, std::slice::from_raw_parts(old_ip as *const u8, insn.len), old_ip, new_ip, (target, target + len), &mut tramp)
                .map_err(|e| format!("inline hook at {target:#x}: {e}"))?;
            old_ip += insn.len;
        }
        tramp.extend_from_slice(&abs_jump(target + len));
        std::ptr::copy_nonoverlapping(abs_jump(detour).as_ptr(), page as *mut u8, 14);
        std::ptr::copy_nonoverlapping(tramp.as_ptr(), (page + TRAMPOLINE_AT) as *mut u8, tramp.len());
        FlushInstructionCache(GetCurrentProcess(), page as *const _, 4096);

        let rel = (page as i64 - (target + PATCH) as i64) as i32;
        let mut patch = [0xE9, 0, 0, 0, 0];
        patch[1..].copy_from_slice(&rel.to_le_bytes());
        let saved = code[..len].to_vec();
        let mut padded = patch.to_vec();
        // The bytes past the jump that belonged to overwritten instructions: int3, never run.
        padded.resize(len, 0xCC);
        if !with_threads_out_of((target, target + len), || write_code(target, &padded))? {
            return Err(format!("inline hook at {target:#x}: the code cannot be made writable ({})", std::io::Error::last_os_error()));
        }
        Ok(Hook { kind: Kind::Inline { target, saved, patch }, detour, original: page + TRAMPOLINE_AT, active: true })
    }

    /// Takes the hook off. Refused (and left in place) when something else has changed the
    /// bytes or the pointer since: another hook on top of this one must be taken off first.
    ///
    /// # Safety
    /// The game must not be relying on the detour's effects being permanent.
    pub unsafe fn remove(&mut self) -> Result<(), String> {
        if !self.active {
            return Ok(());
        }
        match &self.kind {
            Kind::Slot { address } => swap_slot(*address, self.detour, self.original)?,
            Kind::Inline { target, saved, patch } => {
                let (target, saved, patch) = (*target, saved.clone(), *patch);
                // Nothing allocates while the other threads are paused: the outcome is told after.
                let outcome = with_threads_out_of((target, target + saved.len()), || {
                    if std::slice::from_raw_parts(target as *const u8, PATCH) != patch {
                        Some(false)
                    } else {
                        write_code(target, &saved).then_some(true)
                    }
                })?;
                match outcome {
                    Some(true) => {}
                    Some(false) => {
                        let now = std::slice::from_raw_parts(target as *const u8, PATCH);
                        return Err(format!("{target:#x}: its first bytes are no longer this hook's jump ({}): another hook is on top, left in place", hex(now)));
                    }
                    None => return Err(format!("{target:#x}: the code cannot be made writable ({})", std::io::Error::last_os_error())),
                }
                // The trampoline's page stays: a thread may still be in it.
            }
        }
        self.active = false;
        Ok(())
    }
}

unsafe fn swap_slot(address: usize, expected: usize, new: usize) -> Result<(), String> {
    let mut old: PAGE_PROTECTION_FLAGS = 0;
    if VirtualProtect(address as *const _, 8, PAGE_READWRITE, &mut old) == 0 {
        return Err(format!("slot {address:#x}: cannot be made writable ({})", std::io::Error::last_os_error()));
    }
    let r = (*(address as *const AtomicUsize)).compare_exchange(expected, new, Ordering::SeqCst, Ordering::SeqCst);
    VirtualProtect(address as *const _, 8, old, &mut old);
    r.map(|_| ()).map_err(|now| format!("slot {address:#x}: holds {now:#x}, not {expected:#x}: changed by someone else, left as is"))
}

/// The address of the import table entry for `dll!function` (by name) of the module at `base`.
///
/// # Safety
/// `base` must be a module mapped in this process.
pub unsafe fn import_slot(base: usize, dll: &str, function: &str) -> Option<usize> {
    let rd32 = |o: usize| std::ptr::read_unaligned((base + o) as *const u32) as usize;
    let pe = rd32(0x3c);
    if std::ptr::read_unaligned((base + pe) as *const u32) != 0x4550 {
        return None;
    }
    let opt = pe + 24;
    if std::ptr::read_unaligned((base + opt) as *const u16) != 0x20b {
        return None;
    }
    let imports = rd32(opt + 112 + 8);
    if imports == 0 {
        return None;
    }
    let mut d = imports;
    loop {
        let (names, name, thunks) = (rd32(d), rd32(d + 12), rd32(d + 16));
        if name == 0 {
            return None;
        }
        let this = CStr::from_ptr((base + name) as *const _).to_string_lossy();
        if this.eq_ignore_ascii_case(dll) {
            let lookup = if names != 0 { names } else { thunks };
            for i in 0.. {
                let entry = std::ptr::read_unaligned((base + lookup + i * 8) as *const u64);
                if entry == 0 {
                    break;
                }
                // By name (not by ordinal): a hint, then the name.
                if entry & (1 << 63) == 0 {
                    let n = CStr::from_ptr((base + entry as usize + 2) as *const _).to_string_lossy();
                    if n == function {
                        return Some(base + thunks + i * 8);
                    }
                }
            }
        }
        d += 20;
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}

/// `jmp [rip+0]` followed by the address: 14 bytes, reaches anywhere.
fn abs_jump(to: usize) -> [u8; 14] {
    let mut j = [0xFF, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    j[6..].copy_from_slice(&(to as u64).to_le_bytes());
    j
}

/// Writes over code; false when the page cannot be made writable. Allocates nothing.
unsafe fn write_code(at: usize, bytes: &[u8]) -> bool {
    let mut old: PAGE_PROTECTION_FLAGS = 0;
    if VirtualProtect(at as *const _, bytes.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
        return false;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, bytes.len());
    VirtualProtect(at as *const _, bytes.len(), old, &mut old);
    FlushInstructionCache(GetCurrentProcess(), at as *const _, bytes.len());
    true
}

/// A page of executable memory within reach of a `jmp rel32` from `target`.
unsafe fn alloc_near(target: usize) -> Option<usize> {
    const GRAN: usize = 0x10000;
    const RANGE: usize = 0x7FF0_0000;
    let try_at = |at: usize| -> Option<usize> {
        let p = VirtualAlloc(at as *const _, 4096, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE);
        (!p.is_null()).then_some(p as usize)
    };
    let query = |at: usize| -> Option<MEMORY_BASIC_INFORMATION> {
        let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        (VirtualQuery(at as *const _, &mut info, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) != 0).then_some(info)
    };
    let (lo, hi) = (target.saturating_sub(RANGE).max(GRAN), target.saturating_add(RANGE));
    // Upward, region by region.
    let mut at = (target + GRAN - 1) & !(GRAN - 1);
    while at < hi {
        let info = query(at)?;
        if info.State == MEM_FREE {
            if let Some(p) = try_at(at) {
                return Some(p);
            }
            at += GRAN;
        } else {
            at = (info.BaseAddress as usize + info.RegionSize + GRAN - 1) & !(GRAN - 1);
        }
    }
    // Downward.
    let mut at = (target & !(GRAN - 1)).saturating_sub(GRAN);
    while at > lo {
        let Some(info) = query(at) else { break };
        if info.State == MEM_FREE {
            if let Some(p) = try_at(at) {
                return Some(p);
            }
            at -= GRAN;
        } else {
            at = (info.BaseAddress as usize & !(GRAN - 1)).saturating_sub(GRAN);
        }
    }
    None
}

/// The other threads of the process, paused, none with its next instruction in `range`.
struct Paused(Vec<HANDLE>);

impl Drop for Paused {
    fn drop(&mut self) {
        for &h in &self.0 {
            // SAFETY: handles opened and suspended by `pause`.
            unsafe {
                ResumeThread(h);
                CloseHandle(h);
            }
        }
    }
}

#[repr(C, align(16))]
struct AlignedContext(CONTEXT);

/// Runs `f` with the other threads paused out of `range` (retried a while when one is in it).
/// Nothing in `f` may allocate: a paused thread may hold the heap's lock.
unsafe fn with_threads_out_of<R>(range: (usize, usize), f: impl FnOnce() -> R) -> Result<R, String> {
    for _ in 0..100 {
        let ids = other_threads();
        let mut paused = Paused(Vec::with_capacity(ids.len()));
        let mut inside = false;
        for id in ids {
            let h = OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT, 0, id);
            if h.is_null() {
                continue;
            }
            if SuspendThread(h) == u32::MAX {
                CloseHandle(h);
                continue;
            }
            paused.0.push(h);
            let mut ctx: AlignedContext = std::mem::zeroed();
            ctx.0.ContextFlags = 0x0010_0001; // CONTEXT_CONTROL (AMD64): rip, rsp
            if GetThreadContext(h, &mut ctx.0) != 0 {
                let rip = ctx.0.Rip as usize;
                if rip >= range.0 && rip < range.1 {
                    inside = true;
                    break;
                }
            }
        }
        if !inside {
            let r = f();
            drop(paused);
            return Ok(r);
        }
        drop(paused);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    Err(format!("a thread kept running the bytes at {:#x}: tried 100 times, nothing written", range.0))
}

fn other_threads() -> Vec<u32> {
    let mut out = Vec::new();
    // SAFETY: a snapshot handle, closed below; the entry's size is set.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let (pid, me) = (GetCurrentProcessId(), GetCurrentThreadId());
        let mut e: THREADENTRY32 = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut ok = Thread32First(snap, &mut e);
        while ok != 0 {
            if e.th32OwnerProcessID == pid && e.th32ThreadID != me {
                out.push(e.th32ThreadID);
            }
            ok = Thread32Next(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

/// What must change when an instruction is copied elsewhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reloc {
    None,
    /// A `[rip + disp32]` operand, the disp32 at this offset in the instruction.
    Rip(usize),
    /// A `call`/`jmp`/`jcc` rel32, the rel32 at this offset.
    Rel32(usize),
    /// `jmp rel8`.
    Jmp8,
    /// `jcc rel8`, the condition.
    Jcc8(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Insn {
    pub len: usize,
    pub reloc: Reloc,
    /// A `ret` or an unconditional jump: what follows is not this instruction's continuation.
    pub ends: bool,
}

const END: &str = "the code ends inside an instruction";

/// After the ModRM byte at `i` (and its SIB and displacement): the next offset, and where a
/// rip-relative disp32 is.
fn modrm(c: &[u8], mut i: usize) -> Result<(usize, Option<usize>), String> {
    let m = *c.get(i).ok_or(END)?;
    i += 1;
    let (md, rm) = (m >> 6, m & 7);
    if md == 3 {
        return Ok((i, None));
    }
    let mut rip = None;
    if rm == 4 {
        let sib = *c.get(i).ok_or(END)?;
        i += 1;
        if md == 0 && sib & 7 == 5 {
            i += 4;
        }
    } else if md == 0 && rm == 5 {
        rip = Some(i);
        i += 4;
    }
    match md {
        1 => i += 1,
        2 => i += 4,
        _ => {}
    }
    Ok((i, rip))
}

/// Decodes the x64 instruction at the start of `c`: only the ones known for sure (the usual
/// function prologues and plain arithmetic, moves, calls and jumps); anything else is an error.
pub(crate) fn decode(c: &[u8]) -> Result<Insn, String> {
    let at = |i: usize| c.get(i).copied().ok_or_else(|| END.to_string());
    let mut i = 0;
    let mut op16 = false;
    loop {
        match at(i)? {
            0x66 => op16 = true,
            0xF2 | 0xF3 | 0xF0 | 0x2E | 0x3E | 0x26 | 0x36 | 0x64 | 0x65 => {}
            0x67 => return Err("address-size prefix (67) not handled".into()),
            _ => break,
        }
        i += 1;
        if i > 4 {
            return Err("too many prefixes".into());
        }
    }
    let mut w = false;
    if (0x40..=0x4F).contains(&at(i)?) {
        w = at(i)? & 8 != 0;
        i += 1;
    }
    let op = at(i)?;
    i += 1;
    let z = if op16 { 2 } else { 4 };
    let with = |imm: usize| -> Result<(usize, Reloc, bool), String> {
        let (j, rip) = modrm(c, i)?;
        Ok((j + imm, rip.map_or(Reloc::None, Reloc::Rip), false))
    };
    let reg = || c.get(i).map(|m| (m >> 3) & 7).ok_or_else(|| END.to_string());
    let (end, reloc, ends) = match op {
        0x00..=0x03 | 0x08..=0x0B | 0x10..=0x13 | 0x18..=0x1B | 0x20..=0x23 | 0x28..=0x2B | 0x30..=0x33 | 0x38..=0x3B | 0x63 | 0x84..=0x8B | 0x8D | 0x8F | 0xD0..=0xD3 => with(0)?,
        0x80 | 0x83 | 0x6B | 0xC0 | 0xC1 | 0xC6 => with(1)?,
        0x81 | 0x69 | 0xC7 => with(z)?,
        0xF6 => with(if reg()? < 2 { 1 } else { 0 })?,
        0xF7 => with(if reg()? < 2 { z } else { 0 })?,
        0xFE if reg()? < 2 => with(0)?,
        0xFF => match reg()? {
            0 | 1 | 2 | 6 => with(0)?,
            4 => {
                let (j, r, _) = with(0)?;
                (j, r, true)
            }
            r => return Err(format!("FF /{r} not handled")),
        },
        0x50..=0x5F | 0x90 | 0x98 | 0x99 | 0x9C | 0x9D | 0xC9 => (i, Reloc::None, false),
        0x04 | 0x0C | 0x14 | 0x1C | 0x24 | 0x2C | 0x34 | 0x3C | 0xA8 | 0x6A | 0xB0..=0xB7 => (i + 1, Reloc::None, false),
        0x05 | 0x0D | 0x15 | 0x1D | 0x25 | 0x2D | 0x35 | 0x3D | 0xA9 => (i + z, Reloc::None, false),
        0x68 => (i + 4, Reloc::None, false),
        0xB8..=0xBF => (i + if w { 8 } else { z }, Reloc::None, false),
        0xE8 => (i + 4, Reloc::Rel32(i), false),
        0xE9 => (i + 4, Reloc::Rel32(i), true),
        0xEB => (i + 1, Reloc::Jmp8, true),
        0x70..=0x7F => (i + 1, Reloc::Jcc8(op & 0xF), false),
        0xC3 => (i, Reloc::None, true),
        0xC2 => (i + 2, Reloc::None, true),
        0x0F => {
            let op2 = at(i)?;
            i += 1;
            let with2 = |imm: usize| -> Result<(usize, Reloc, bool), String> {
                let (j, rip) = modrm(c, i)?;
                Ok((j + imm, rip.map_or(Reloc::None, Reloc::Rip), false))
            };
            match op2 {
                0x10..=0x17 | 0x1F | 0x28..=0x2F | 0x40..=0x4F | 0x51..=0x6F | 0x7E | 0x7F | 0x90..=0x9F | 0xAF | 0xB6 | 0xB7 | 0xBE | 0xBF | 0xD4 | 0xD6 | 0xDB | 0xEB
                | 0xEF | 0xFE => with2(0)?,
                0x70 | 0xC6 => with2(1)?,
                0x80..=0x8F => (i + 4, Reloc::Rel32(i), false),
                _ => return Err(format!("opcode 0F {op2:02X} not handled")),
            }
        }
        0xCC => return Err("int3 (CC): not the start of a function, or a debugger's breakpoint".into()),
        _ => return Err(format!("opcode {op:02X} not handled")),
    };
    if end > c.len() {
        return Err(END.into());
    }
    if end > 15 {
        return Err("instruction longer than 15 bytes".into());
    }
    Ok(Insn { len: end, reloc, ends })
}

/// Appends `insn` (its bytes `src`, at `old_ip`) to `out` as it must be at `new_ip`.
/// `stolen` is the span being overwritten: a jump into it cannot be copied.
pub(crate) fn relocate(insn: &Insn, src: &[u8], old_ip: usize, new_ip: usize, stolen: (usize, usize), out: &mut Vec<u8>) -> Result<(), String> {
    let fits = |v: i64| -> Result<i32, String> { i32::try_from(v).map_err(|_| "a relative address does not reach the trampoline".to_string()) };
    let into_stolen = |dest: usize| dest >= stolen.0 && dest < stolen.1 && dest != stolen.0;
    match insn.reloc {
        Reloc::None => out.extend_from_slice(src),
        Reloc::Rip(o) | Reloc::Rel32(o) => {
            let disp = i32::from_le_bytes(src[o..o + 4].try_into().unwrap_or_default()) as i64;
            let dest = (old_ip as i64 + insn.len as i64 + disp) as usize;
            if into_stolen(dest) {
                return Err(format!("an instruction refers to {dest:#x}, inside the bytes the jump overwrites"));
            }
            let new = fits(dest as i64 - (new_ip + insn.len) as i64)?;
            let mut b = src.to_vec();
            b[o..o + 4].copy_from_slice(&new.to_le_bytes());
            out.extend_from_slice(&b);
        }
        Reloc::Jmp8 | Reloc::Jcc8(_) => {
            let disp = src[insn.len - 1] as i8 as i64;
            let dest = (old_ip as i64 + insn.len as i64 + disp) as usize;
            if into_stolen(dest) {
                return Err(format!("a short jump goes to {dest:#x}, inside the bytes the jump overwrites"));
            }
            let (mut b, n) = match insn.reloc {
                Reloc::Jcc8(cc) => (vec![0x0F, 0x80 | cc], 6),
                _ => (vec![0xE9], 5),
            };
            b.extend_from_slice(&fits(dest as i64 - (new_ip + n) as i64)?.to_le_bytes());
            out.extend_from_slice(&b);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn len(b: &[u8]) -> usize {
        decode(b).unwrap().len
    }

    #[test]
    fn lengths() {
        // Standard x64 encodings (Intel SDM), the usual MSVC prologue instructions.
        assert_eq!(len(&[0x48, 0x89, 0x5C, 0x24, 0x08]), 5); // mov [rsp+8], rbx
        assert_eq!(len(&[0x40, 0x53]), 2); // push rbx
        assert_eq!(len(&[0x57]), 1); // push rdi
        assert_eq!(len(&[0x48, 0x83, 0xEC, 0x20]), 4); // sub rsp, 0x20
        assert_eq!(len(&[0x48, 0x81, 0xEC, 0x00, 0x01, 0x00, 0x00]), 7); // sub rsp, 0x100
        assert_eq!(len(&[0x48, 0x8B, 0xC4]), 3); // mov rax, rsp
        assert_eq!(len(&[0x0F, 0x29, 0x74, 0x24, 0x20]), 5); // movaps [rsp+0x20], xmm6
        assert_eq!(len(&[0x48, 0xB8, 1, 2, 3, 4, 5, 6, 7, 8]), 10); // mov rax, imm64
        assert_eq!(len(&[0xB8, 1, 0, 0, 0]), 5); // mov eax, 1
        assert_eq!(len(&[0x66, 0xB8, 1, 0]), 4); // mov ax, 1
        assert_eq!(len(&[0xC7, 0x05, 0, 0, 0, 0, 1, 0, 0, 0]), 10); // mov [rip+0], 1
        assert_eq!(decode(&[0x48, 0x8D, 0x05, 0x10, 0, 0, 0]).unwrap().reloc, Reloc::Rip(3)); // lea rax, [rip+0x10]
        assert_eq!(decode(&[0xE9, 0, 0, 0, 0]).unwrap(), Insn { len: 5, reloc: Reloc::Rel32(1), ends: true });
        assert_eq!(decode(&[0xFF, 0x25, 0, 0, 0, 0]).unwrap(), Insn { len: 6, reloc: Reloc::Rip(2), ends: true });
        assert_eq!(decode(&[0x74, 0x05]).unwrap().reloc, Reloc::Jcc8(4));
        assert!(decode(&[0xC5, 0xF8, 0x77]).is_err()); // vzeroupper: VEX, not handled
        assert!(decode(&[0xCC]).is_err());
        assert!(decode(&[0x48, 0x89]).is_err()); // cut short
    }

    #[test]
    fn relocations() {
        // lea rax, [rip+0x10] at 0x1000 moved to 0x2000: same target, 0x1017.
        let insn = decode(&[0x48, 0x8D, 0x05, 0x10, 0, 0, 0]).unwrap();
        let mut out = Vec::new();
        relocate(&insn, &[0x48, 0x8D, 0x05, 0x10, 0, 0, 0], 0x1000, 0x2000, (0x1000, 0x1007), &mut out).unwrap();
        assert_eq!(i32::from_le_bytes(out[3..7].try_into().unwrap()), 0x1017 - 0x2007);
        // jz +5 becomes jz rel32.
        let insn = decode(&[0x74, 0x05]).unwrap();
        let mut out = Vec::new();
        relocate(&insn, &[0x74, 0x05], 0x1000, 0x2000, (0x1000, 0x1002), &mut out).unwrap();
        assert_eq!(&out[..2], &[0x0F, 0x84]);
        assert_eq!(i32::from_le_bytes(out[2..6].try_into().unwrap()), 0x1007 - 0x2006);
        // A short jump back into the overwritten bytes is refused.
        let insn = decode(&[0xEB, 0xFF]).unwrap(); // at 0x1001: to 0x1002
        let mut out = Vec::new();
        assert!(relocate(&insn, &[0xEB, 0xFF], 0x1001, 0x2000, (0x1000, 0x1005), &mut out).is_err());
    }

    /// Machine code in executable memory, as a function.
    unsafe fn code(bytes: &[u8]) -> usize {
        let p = VirtualAlloc(std::ptr::null(), 4096, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE) as usize;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len());
        p
    }

    static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn plus_1000(a: u64, b: u64) -> u64 {
        let f: unsafe extern "C" fn(u64, u64) -> u64 = std::mem::transmute(ORIGINAL.load(Ordering::SeqCst));
        f(a, b) + 1000
    }

    #[test]
    fn inline_hook_runs_detour_and_original() {
        unsafe {
            // mov [rsp+8], rcx ; lea rax, [rcx+rdx] ; ret
            let f = code(&[0x48, 0x89, 0x4C, 0x24, 0x08, 0x48, 0x8D, 0x04, 0x11, 0xC3]);
            let call: unsafe extern "C" fn(u64, u64) -> u64 = std::mem::transmute(f);
            assert_eq!(call(2, 3), 5);
            let mut h = Hook::inline(f, plus_1000 as *const () as usize).unwrap();
            ORIGINAL.store(h.original(), Ordering::SeqCst);
            assert_eq!(call(2, 3), 1005);
            h.remove().unwrap();
            assert_eq!(call(2, 3), 5);
        }
    }

    static ORIGINAL2: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn doubled(a: u64) -> u64 {
        let f: unsafe extern "C" fn(u64) -> u64 = std::mem::transmute(ORIGINAL2.load(Ordering::SeqCst));
        f(a) * 2
    }

    #[test]
    fn inline_hook_moves_rip_relative() {
        unsafe {
            // mov rax, [rip+57] ; add rax, rcx ; ret   with 40 at +64
            let mut b = vec![0x48, 0x8B, 0x05, 57, 0, 0, 0, 0x48, 0x01, 0xC8, 0xC3];
            b.resize(64, 0xCC);
            b.extend_from_slice(&40u64.to_le_bytes());
            let f = code(&b);
            let call: unsafe extern "C" fn(u64) -> u64 = std::mem::transmute(f);
            assert_eq!(call(2), 42);
            let mut h = Hook::inline(f, doubled as *const () as usize).unwrap();
            ORIGINAL2.store(h.original(), Ordering::SeqCst);
            assert_eq!(call(2), 84);
            h.remove().unwrap();
            assert_eq!(call(2), 42);
        }
    }

    #[test]
    fn inline_hook_refuses_short_function() {
        unsafe {
            let f = code(&[0x31, 0xC0, 0xC3, 0xCC, 0xCC, 0xCC]); // xor eax, eax ; ret
            let e = Hook::inline(f, plus_1000 as *const () as usize).unwrap_err();
            assert!(e.contains("shorter"), "{e}");
        }
    }

    unsafe extern "system" fn always_7() -> i32 {
        7
    }

    #[test]
    fn import_hook() {
        use windows_sys::Win32::System::Diagnostics::Debug::IsDebuggerPresent;
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        unsafe {
            let me = GetModuleHandleW(std::ptr::null()) as usize;
            let before = IsDebuggerPresent();
            let mut h = Hook::import(me, "kernel32.dll", "IsDebuggerPresent", always_7 as *const () as usize).unwrap();
            assert_eq!(IsDebuggerPresent(), 7);
            h.remove().unwrap();
            assert_eq!(IsDebuggerPresent(), before);
            assert!(Hook::import(me, "kernel32.dll", "NoSuchFunction", always_7 as *const () as usize).is_err());
        }
    }
}
