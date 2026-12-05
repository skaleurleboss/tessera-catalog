//! Loads the host DLL into a game with a thread of its own, then waits until the host says its
//! mods are in (or a time limit), to report it.
//!
//! The loader does not pause the game: the host does, from inside, while the mods initialise,
//! and resumes it itself (crates/host/src/pause.rs). So nothing depends on this process staying
//! alive: killed at any point, it never leaves the game frozen.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateRemoteThread, GetExitCodeProcess, GetExitCodeThread, OpenProcess, WaitForMultipleObjects, WaitForSingleObject,
    PROCESS_CREATE_THREAD, PROCESS_QUERY_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
};

/// Tests only: `TESSERA_TEST_STALL=<stage>:<ms>` makes the loader wait at `stage`, so a test
/// can kill it at that exact point. Stages: `before-inject` (game found, nothing done yet),
/// `after-thread` (the host's thread created, not yet waited on). Unset: no effect.
fn test_stall(stage: &str) {
    let Ok(v) = std::env::var("TESSERA_TEST_STALL") else { return };
    if let Some((s, ms)) = v.split_once(':') {
        if s == stage {
            println!("tessera: test stall at {stage} for {ms} ms");
            std::thread::sleep(std::time::Duration::from_millis(ms.parse().unwrap_or(0)));
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Closes a handle when dropped.
struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: a handle this module opened.
            unsafe { CloseHandle(self.0) };
        }
    }
}

fn event(name: &str) -> Owned {
    let w = wide(name);
    // SAFETY: NUL-terminated name; manual-reset, not set.
    Owned(unsafe { CreateEventW(null(), 1, 0, w.as_ptr()) })
}

pub fn load_paused(pid: u32, dll: &Path) -> Result<String, String> {
    load_then(pid, dll, || {})
}

/// As [`load_paused`], running `loaded` once the host DLL is in the game, before waiting for its
/// mods (a game started paused with `load_at` must run for its mods to load).
pub fn load_then(pid: u32, dll: &Path, loaded: impl FnOnce()) -> Result<String, String> {
    let access = PROCESS_CREATE_THREAD | PROCESS_QUERY_INFORMATION | PROCESS_VM_OPERATION | PROCESS_VM_WRITE | PROCESS_VM_READ | PROCESS_SYNCHRONIZE;
    // SAFETY: plain Win32 calls; every handle is owned by a guard, every buffer outlives its use.
    unsafe {
        let process = Owned(OpenProcess(access, 0, pid));
        if process.0.is_null() {
            let e = GetLastError();
            return Err(if e == 5 {
                "the game's process refused access (error 5): start Tessera as administrator (the app, or a terminal opened as administrator)".into()
            } else {
                format!("OpenProcess failed (error {e})")
            });
        }
        // Set by the host: `ready` once its mods are in, `letgo` if it resumed the game after
        // 20 s with mods still loading.
        let ready = event(&format!("Local\\tessera-ready-{pid}"));
        let letgo = event(&format!("Local\\tessera-letgo-{pid}"));
        test_stall("before-inject");

        let path: Vec<u16> = dll.as_os_str().encode_wide().chain(Some(0)).collect();
        let bytes = path.len() * 2;
        let remote = VirtualAllocEx(process.0, null(), bytes, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        if remote.is_null() {
            return Err(format!("VirtualAllocEx failed (error {})", GetLastError()));
        }
        let free = |p: *mut c_void| VirtualFreeEx(process.0, p, 0, MEM_RELEASE);
        if WriteProcessMemory(process.0, remote, path.as_ptr().cast(), bytes, null_mut()) == 0 {
            let e = GetLastError();
            free(remote);
            return Err(format!("WriteProcessMemory failed (error {e})"));
        }
        // kernel32 sits at the same address in every process of a boot.
        let kernel32 = GetModuleHandleW(wide("kernel32.dll").as_ptr());
        let load = GetProcAddress(kernel32, c"LoadLibraryW".as_ptr().cast()).ok_or("no LoadLibraryW")?;
        let start: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(load);
        let thread = Owned(CreateRemoteThread(process.0, null(), 0, Some(start), remote, 0, null_mut()));
        if thread.0.is_null() {
            let e = GetLastError();
            free(remote);
            return Err(format!("CreateRemoteThread failed (error {e})"));
        }
        test_stall("after-thread");

        // The game is running: LoadLibrary gets the loader lock as soon as the game lets go of it.
        let mut notes: Vec<String> = Vec::new();
        if WaitForSingleObject(thread.0, 30_000) != WAIT_OBJECT_0 {
            free(remote);
            return Err("the host DLL did not finish loading within 30 s".into());
        }
        let mut code = 0u32;
        GetExitCodeThread(thread.0, &mut code);
        free(remote);
        if code == 0 {
            return Err("the host DLL did not load in the game (LoadLibraryW returned 0); the game goes on without mods".into());
        }
        loaded();
        // The host pauses the game while mods load, and lets it go after 20 s at most.
        let handles = [ready.0, process.0, letgo.0];
        match WaitForMultipleObjects(3, handles.as_ptr(), 0, 25_000) {
            WAIT_OBJECT_0 => {}
            w if w == WAIT_OBJECT_0 + 1 => {
                let mut exit = 0u32;
                GetExitCodeProcess(process.0, &mut exit);
                return Err(format!("the game ended while its mods were loading (exit code {exit:#x}): see the host's log"));
            }
            w if w == WAIT_OBJECT_0 + 2 => notes.push("the mods took more than 20 s: the game was let go before they all loaded".into()),
            _ => notes.push("no word from the host within 25 s: see the host's log".into()),
        }
        let mut report = format!("host loaded in pid {pid}; game resumed");
        for n in notes {
            report.push_str("; ");
            report.push_str(&n);
        }
        Ok(report)
    }
}

/// A game started paused: its first thread has not run a single instruction of its code.
pub struct Started {
    pub pid: u32,
    process: Owned,
    thread: Owned,
    resumed: std::sync::atomic::AtomicBool,
}

impl Started {
    /// Lets the game's first thread go.
    /// Lets the game's first thread go (once: later calls do nothing).
    pub fn resume(&self) {
        if !self.resumed.swap(true, std::sync::atomic::Ordering::SeqCst) {
            // SAFETY: the thread handle CreateProcessW gave.
            unsafe { windows_sys::Win32::System::Threading::ResumeThread(self.thread.0) };
        }
        let _ = &self.process;
    }
}

/// A job object that ends its processes when it is closed (when this process ends).
/// Held, never read: closing its handle is what ends the processes.
pub struct Job(#[allow(dead_code)] Owned);

/// Puts a process just started in a job that ends it with this process. None when Windows
/// refuses (the process then outlives this one).
pub fn kill_with_me(started: &Started) -> Option<Job> {
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    // SAFETY: a fresh job handle, owned below; the struct's size is given.
    unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return None;
        }
        let job = Owned(job);
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
        if SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, &info as *const _ as *const _, size) == 0 {
            return None;
        }
        (AssignProcessToJobObject(job.0, started.process.0) != 0).then_some(Job(job))
    }
}

/// Starts `exe` with `args`, paused (CREATE_SUSPENDED), in its own folder.
pub fn start_suspended(exe: &Path, args: &[String]) -> Result<Started, String> {
    use windows_sys::Win32::System::Threading::{CreateProcessW, CREATE_SUSPENDED, PROCESS_INFORMATION, STARTUPINFOW};
    let quote = |a: &str| if a.is_empty() || a.contains([' ', '\t', '"']) { format!("\"{}\"", a.replace('"', "\\\"")) } else { a.to_string() };
    let mut line = quote(&exe.to_string_lossy());
    for a in args {
        line.push(' ');
        line.push_str(&quote(a));
    }
    let mut line: Vec<u16> = line.encode_utf16().chain(Some(0)).collect();
    let app: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let dir: Vec<u16> = exe.parent().map(|d| d.as_os_str().encode_wide().chain(Some(0)).collect()).unwrap_or_else(|| vec![0]);
    // SAFETY: every string is NUL-terminated; the structs are sized; the handles are owned below.
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        if CreateProcessW(app.as_ptr(), line.as_mut_ptr(), null(), null(), 0, CREATE_SUSPENDED, null(), dir.as_ptr(), &si, &mut pi) == 0 {
            return Err(format!("{}: CreateProcess failed (error {})", exe.display(), GetLastError()));
        }
        Ok(Started { pid: pi.dwProcessId, process: Owned(pi.hProcess), thread: Owned(pi.hThread), resumed: Default::default() })
    }
}
