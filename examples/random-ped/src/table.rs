//! The game's native registration table (1158.16, per OpenV's docs/re/01-native-table.md):
//! 256 bucket pointers at RVA 0x3ED4C20, indexed by hash & 0xff; each node holds up to 7
//! handlers (plain pointers at +0x10 + i*8), a count at +0x48 (XOR dword[+0x4c] XOR
//! (u32)(node+0x48)) and a next pointer at +0x00/+0x04 (each half XOR (u32)node XOR dword[+0x08]).
//!
//! Only the handler slots are read and one is written: no code of the game is touched.

use std::ffi::c_void;

use windows_sys::Win32::System::Memory::{VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_GUARD, PAGE_NOACCESS};

pub const TABLE_RVA: usize = 0x3ED4C20;

fn readable(address: usize, len: usize) -> bool {
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: VirtualQuery only describes memory.
    if unsafe { VirtualQuery(address as *const c_void, &mut info, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
        return false;
    }
    let end = info.BaseAddress as usize + info.RegionSize;
    info.State == MEM_COMMIT && info.Protect & (PAGE_GUARD | PAGE_NOACCESS) == 0 && info.Protect != 0 && address + len <= end
}

unsafe fn u32_at(a: usize) -> u32 {
    std::ptr::read_unaligned(a as *const u32)
}

/// Every handler slot in the table: (address of the slot, handler). `None` when the table is
/// not (yet) a well-formed one.
pub fn slots(base: usize) -> Option<Vec<(usize, usize)>> {
    let table = base + TABLE_RVA;
    if !readable(table, 256 * 8) {
        return None;
    }
    let mut out = Vec::new();
    for bucket in 0..256 {
        // SAFETY: checked readable above.
        let mut node = unsafe { std::ptr::read_unaligned((table + bucket * 8) as *const usize) };
        let mut chain = 0;
        while node != 0 {
            chain += 1;
            if chain > 64 || !readable(node, 0x100) {
                return None;
            }
            // SAFETY: a readable node of 0x100 bytes.
            unsafe {
                let key = (node as u32) ^ u32_at(node + 8);
                let count = u32_at(node + 0x48) ^ u32_at(node + 0x4c) ^ ((node + 0x48) as u32);
                if count > 7 {
                    return None;
                }
                for i in 0..count as usize {
                    let slot = node + 0x10 + i * 8;
                    out.push((slot, std::ptr::read_unaligned(slot as *const usize)));
                }
                let lo = u32_at(node) ^ key;
                let hi = u32_at(node + 4) ^ key;
                node = (u64::from(hi) << 32 | u64::from(lo)) as usize;
            }
        }
    }
    Some(out)
}
