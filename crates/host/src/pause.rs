//! The host pauses the game itself while mods initialise: it suspends every other thread of
//! the process, and resumes exactly those, exactly once. Nothing outside the game is needed
//! to resume it, so `tessera.exe` dying at any point never leaves the game frozen; and since
//! only the host's own suspensions are undone, threads the game keeps suspended for its own
//! reasons stay suspended.
//!
//! A watchdog thread, started before the pause, resumes the game after 20 s whatever the mods
//! are doing (one stuck in its init, or one waiting on a lock a paused thread holds).
//!
//! While game threads are suspended, the host must not need a lock one of them may hold. The
//! handle list is allocated before the first suspension, so pausing allocates nothing; loading
//! the mods afterwards does allocate, which was equally true when the loader paused the game
//! from outside: the watchdog is the way out if that ever blocks.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcessId, GetCurrentThreadId, OpenThread, ResumeThread, SetEvent, SuspendThread, WaitForSingleObject,
    THREAD_SUSPEND_RESUME,
};

const MAX_THREADS: usize = 8192;

/// Handles of the threads this host suspended (as usize, to be Send).
static SUSPENDED: Mutex<Vec<usize>> = Mutex::new(Vec::new());
static RESUMED: AtomicBool = AtomicBool::new(false);
static WATCHDOG_TID: AtomicU32 = AtomicU32::new(0);

/// Suspends every thread of this process but the caller and `exclude`. Several passes, as a
/// thread still running may create another meanwhile. Returns how many were suspended.
///
/// # Safety
/// Call once, from the host's worker thread.
pub unsafe fn pause_others(exclude: &[u32]) -> usize {
    let pid = GetCurrentProcessId();
    let me = GetCurrentThreadId();
    let mut handles: Vec<usize> = Vec::with_capacity(MAX_THREADS);
    let mut seen: Vec<u32> = Vec::with_capacity(MAX_THREADS);
    for _pass in 0..5 {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap == INVALID_HANDLE_VALUE {
            break;
        }
        let mut e: THREADENTRY32 = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut new = 0;
        let mut ok = Thread32First(snap, &mut e);
        while ok != 0 {
            let tid = e.th32ThreadID;
            if e.th32OwnerProcessID == pid && tid != me && !exclude.contains(&tid) && !seen.contains(&tid) && handles.len() < MAX_THREADS {
                let h = OpenThread(THREAD_SUSPEND_RESUME, 0, tid);
                if !h.is_null() {
                    if SuspendThread(h) != u32::MAX {
                        handles.push(h as usize);
                        seen.push(tid);
                        new += 1;
                    } else {
                        CloseHandle(h);
                    }
                }
            }
            ok = Thread32Next(snap, &mut e);
        }
        CloseHandle(snap);
        if new == 0 {
            break;
        }
    }
    let n = handles.len();
    *SUSPENDED.lock().unwrap_or_else(|e| e.into_inner()) = handles;
    n
}

/// Resumes what [`pause_others`] suspended, once: true for the call that did it.
pub fn resume_all() -> bool {
    if RESUMED.swap(true, Ordering::SeqCst) {
        return false;
    }
    let handles = std::mem::take(&mut *SUSPENDED.lock().unwrap_or_else(|e| e.into_inner()));
    for h in handles {
        // SAFETY: handles this module opened with THREAD_SUSPEND_RESUME, each suspended once.
        unsafe {
            ResumeThread(h as HANDLE);
            CloseHandle(h as HANDLE);
        }
    }
    true
}

/// Starts the watchdog: after `ms` it resumes the game unless [`Watchdog::disarm`] came first,
/// and then calls `on_timeout`. Returns once the thread runs, with its id (to leave it out of
/// the pause).
pub fn watchdog(ms: u32, on_timeout: impl FnOnce() + Send + 'static) -> Watchdog {
    // SAFETY: an unnamed manual-reset event, owned by the watchdog for the process's life.
    let ev = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) } as usize;
    std::thread::spawn(move || {
        // SAFETY: plain calls on our own event.
        unsafe {
            WATCHDOG_TID.store(GetCurrentThreadId(), Ordering::SeqCst);
            if WaitForSingleObject(ev as HANDLE, ms) == WAIT_TIMEOUT && resume_all() {
                on_timeout();
            }
        }
    });
    while WATCHDOG_TID.load(Ordering::SeqCst) == 0 {
        std::thread::yield_now();
    }
    Watchdog { event: ev, tid: WATCHDOG_TID.load(Ordering::SeqCst) }
}

pub struct Watchdog {
    event: usize,
    pub tid: u32,
}

impl Watchdog {
    pub fn disarm(&self) {
        // SAFETY: the watchdog's event, never closed.
        unsafe { SetEvent(self.event as HANDLE) };
    }
}
