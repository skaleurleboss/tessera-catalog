//! When the game crashes: a report naming the module the crash happened in and the mods found
//! on the crashing thread's stack (as Minecraft's crash reports name "suspected mods"), and a
//! minidump for a debugger, in `crashes/` beside the host. Then the game's own handler, if it
//! had one, runs as before.
//!
//! Only crashes nobody handled reach here; a game that installs its own handler after the host
//! (many do) replaces this one, and then no report is written.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use windows_sys::Win32::Foundation::{GENERIC_WRITE, HMODULE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL};
use windows_sys::Win32::System::Diagnostics::Debug::{
    MiniDumpNormal, MiniDumpWithIndirectlyReferencedMemory, MiniDumpWriteDump, SetUnhandledExceptionFilter, EXCEPTION_POINTERS,
    MINIDUMP_EXCEPTION_INFORMATION,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT};
use windows_sys::Win32::System::Memory::{VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_GUARD, PAGE_NOACCESS};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId};

/// A loaded mod's DLL: id, where it is in memory.
static MODS: Mutex<Vec<(String, usize, usize)>> = Mutex::new(Vec::new());
static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
static GAME: Mutex<String> = Mutex::new(String::new());
static PREVIOUS: AtomicUsize = AtomicUsize::new(0);
static IN_CRASH: AtomicBool = AtomicBool::new(false);

/// Watches for crashes in `game`, reports going to `dir`.
pub fn install(dir: PathBuf, game: &str) {
    *DIR.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir);
    *GAME.lock().unwrap_or_else(|e| e.into_inner()) = game.to_string();
    // SAFETY: the filter is a plain function; the previous one is kept to be called after.
    let previous = unsafe { SetUnhandledExceptionFilter(Some(filter)) };
    PREVIOUS.store(previous.map_or(0, |f| f as usize), Ordering::SeqCst);
}

/// Remembers a mod's DLL, to name it when a crash comes from it.
pub fn add_mod(id: &str, module: HMODULE) {
    use windows_sys::Win32::System::ProcessStatus::{GetModuleInformation, MODULEINFO};
    let mut info: MODULEINFO = unsafe { std::mem::zeroed() };
    // SAFETY: a module this process loaded; the struct size is given.
    if unsafe { GetModuleInformation(GetCurrentProcess(), module, &mut info, std::mem::size_of::<MODULEINFO>() as u32) } != 0 {
        MODS.lock().unwrap_or_else(|e| e.into_inner()).push((id.to_string(), info.lpBaseOfDll as usize, info.SizeOfImage as usize));
    }
}

fn module_of(address: usize) -> Option<(String, usize)> {
    let mut module: HMODULE = std::ptr::null_mut();
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    // SAFETY: the address is only looked up, the handle is not counted.
    if unsafe { GetModuleHandleExW(flags, address as *const u16, &mut module) } == 0 {
        return None;
    }
    let mut buf = [0u16; 1024];
    // SAFETY: the buffer's length is given.
    let n = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    Some((String::from_utf16_lossy(&buf[..n]), address - module as usize))
}

/// The readable span of memory from `address` on, at most `max` bytes.
fn readable_from(address: usize, max: usize) -> usize {
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: describes the page only.
    if unsafe { VirtualQuery(address as *const _, &mut info, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
        return 0;
    }
    if info.State != MEM_COMMIT || info.Protect & (PAGE_NOACCESS | PAGE_GUARD) != 0 {
        return 0;
    }
    (info.BaseAddress as usize + info.RegionSize).saturating_sub(address).min(max)
}

fn exception_name(code: i32) -> &'static str {
    match code as u32 {
        0xC0000005 => "access violation (read or write at a bad address)",
        0xC0000094 => "integer division by zero",
        0xC00000FD => "stack overflow",
        0xC000001D => "illegal instruction",
        0xC0000409 => "stack buffer overrun / fast fail",
        0x80000003 => "breakpoint",
        0xE06D7363 => "C++ exception not caught",
        0xC0000374 => "heap corruption",
        _ => "exception",
    }
}

/// The report's text for this crash.
///
/// # Safety
/// `info` must be the pointers Windows passed to the filter.
unsafe fn report(info: &EXCEPTION_POINTERS) -> String {
    let record = &*info.ExceptionRecord;
    let context = &*info.ContextRecord;
    let address = record.ExceptionAddress as usize;
    let mods = MODS.lock().map(|m| m.clone()).unwrap_or_default();
    let in_mod = |a: usize| mods.iter().find(|(_, b, s)| a >= *b && a < b + s).map(|(id, _, _)| id.clone());
    let mut r = String::new();
    let _ = writeln!(r, "Tessera crash report");
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let _ = writeln!(r, "time (unix)   {secs}");
    let _ = writeln!(r, "game          {}", GAME.lock().map(|g| g.clone()).unwrap_or_default());
    let _ = writeln!(r, "process       {}, thread {}", GetCurrentProcessId(), GetCurrentThreadId());
    let _ = writeln!(r, "exception     {:#010x}: {}", record.ExceptionCode as u32, exception_name(record.ExceptionCode));
    if record.ExceptionCode as u32 == 0xC0000005 && record.NumberParameters >= 2 {
        let what = match record.ExceptionInformation[0] {
            0 => "reading",
            1 => "writing",
            8 => "executing",
            _ => "touching",
        };
        let _ = writeln!(r, "              {what} {:#x}", record.ExceptionInformation[1]);
    }
    match module_of(address) {
        Some((m, off)) => {
            let _ = writeln!(r, "at            {address:#x} = {m} + {off:#x}");
        }
        None => {
            let _ = writeln!(r, "at            {address:#x} (in no module: code jumped somewhere wrong)");
        }
    }
    // Mods seen on the stack: return addresses into their code, most often first.
    let rsp = context.Rsp as usize;
    let span = readable_from(rsp, 256 * 1024);
    let mut seen: Vec<(String, usize)> = Vec::new();
    for at in (rsp..rsp + span).step_by(8) {
        let value = std::ptr::read_unaligned(at as *const usize);
        if let Some(id) = in_mod(value) {
            match seen.iter_mut().find(|(i, _)| *i == id) {
                Some(s) => s.1 += 1,
                None => seen.push((id, 1)),
            }
        }
    }
    let faulting = in_mod(address);
    let _ = writeln!(r);
    match &faulting {
        Some(id) => {
            let _ = writeln!(r, "SUSPECT       {id}: the crash happened in its code");
        }
        None => {
            let _ = writeln!(r, "The crash did not happen in a mod's code.");
        }
    }
    seen.sort_by_key(|s| std::cmp::Reverse(s.1));
    for (id, n) in seen.iter().filter(|(id, _)| Some(id) != faulting.as_ref()) {
        let _ = writeln!(r, "on the stack  {id} ({n} return address(es)): it called into what crashed, or was called by it");
    }
    if faulting.is_none() && seen.is_empty() {
        let _ = writeln!(r, "No mod on the crashing thread's stack: probably not a mod's doing (or a mod's hook that left no trace).");
    }
    let _ = writeln!(r, "\nmods loaded   {}", if mods.is_empty() { "none".into() } else { mods.iter().map(|m| m.0.as_str()).collect::<Vec<_>>().join(", ") });
    let _ = writeln!(r, "registers     rip {:#x} rsp {:#x} rbp {:#x} rax {:#x} rcx {:#x} rdx {:#x}", context.Rip, context.Rsp, context.Rbp, context.Rax, context.Rcx, context.Rdx);
    r
}

unsafe extern "system" fn filter(info: *const EXCEPTION_POINTERS) -> i32 {
    // A crash while reporting one: straight to the next handler.
    if !info.is_null() && !IN_CRASH.swap(true, Ordering::SeqCst) {
        let dir = DIR.lock().ok().and_then(|d| d.clone());
        if let Some(dir) = dir {
            let _ = std::fs::create_dir_all(&dir);
            let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let base = dir.join(format!("crash-{secs}"));
            let text = report(&*info);
            let dump = base.with_extension("dmp");
            let wrote_dump = write_dump(&dump, info);
            let text = format!("{text}minidump      {}\n", if wrote_dump { dump.display().to_string() } else { "not written".into() });
            let _ = std::fs::write(base.with_extension("txt"), &text);
            crate::log_line("host", &format!("the game crashed: report in {}", base.with_extension("txt").display()));
        }
    }
    match PREVIOUS.load(Ordering::SeqCst) {
        0 => 0, // EXCEPTION_CONTINUE_SEARCH: Windows' own handling
        f => {
            let f: unsafe extern "system" fn(*const EXCEPTION_POINTERS) -> i32 = std::mem::transmute(f);
            f(info)
        }
    }
}

unsafe fn write_dump(path: &std::path::Path, info: *const EXCEPTION_POINTERS) -> bool {
    let wide: Vec<u16> = path.as_os_str().encode_wide_nul();
    let file = CreateFileW(wide.as_ptr(), GENERIC_WRITE, 0, std::ptr::null(), CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, std::ptr::null_mut());
    if file == INVALID_HANDLE_VALUE {
        return false;
    }
    let exception = MINIDUMP_EXCEPTION_INFORMATION { ThreadId: GetCurrentThreadId(), ExceptionPointers: info as *mut _, ClientPointers: 0 };
    let ok = MiniDumpWriteDump(GetCurrentProcess(), GetCurrentProcessId(), file, MiniDumpNormal | MiniDumpWithIndirectlyReferencedMemory, &exception, std::ptr::null(), std::ptr::null()) != 0;
    windows_sys::Win32::Foundation::CloseHandle(file);
    ok
}

trait WideNul {
    fn encode_wide_nul(&self) -> Vec<u16>;
}

impl WideNul for std::ffi::OsStr {
    fn encode_wide_nul(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain(Some(0)).collect()
    }
}
