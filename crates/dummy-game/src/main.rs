//! A stand-in "game" for end-to-end tests of the loader.
//! `dummy-game [seconds] [tick file] [canary]`: lives for `seconds` (20 by default); with a
//! tick file, appends the time in ms every 20 ms, so a test can see when it was paused.
//! With `canary`, it also creates a thread suspended on purpose and never resumes it, like a
//! game that starts a worker later: if anything resumes it, it writes `WOKE` to
//! `<tick file>.canary`. Resuming the process more often than pausing it would do that.
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::System::Threading::{CreateThread, CREATE_SUSPENDED};

static mut CANARY_FILE: Option<String> = None;

unsafe extern "system" fn canary(_: *mut core::ffi::c_void) -> u32 {
    #[allow(static_mut_refs)]
    if let Some(p) = CANARY_FILE.as_ref() {
        let _ = std::fs::write(p, "WOKE\n");
    }
    0
}

fn main() {
    let mut args = std::env::args().skip(1);
    let secs: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(20);
    let ticks = args.next();
    let with_canary = args.next().as_deref() == Some("canary");
    println!("dummy-game: pid {}, living {secs} s", std::process::id());
    // Imports version.dll, as many games do: what Tessera's proxy DLL stands in for.
    let me: Vec<u16> = std::env::current_exe().unwrap_or_default().as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: a NUL-terminated path; the handle argument may be null.
    let size = unsafe { windows_sys::Win32::Storage::FileSystem::GetFileVersionInfoSizeW(me.as_ptr(), std::ptr::null_mut()) };
    println!("dummy-game: version info {size} bytes");
    if let (true, Some(t)) = (with_canary, ticks.as_ref()) {
        // SAFETY: set once before the thread exists; the thread only reads it.
        unsafe {
            CANARY_FILE = Some(format!("{t}.canary"));
            let h = CreateThread(std::ptr::null(), 0, Some(canary), std::ptr::null(), CREATE_SUSPENDED, std::ptr::null_mut());
            assert!(!h.is_null(), "canary thread");
        }
    }
    let end = Instant::now() + Duration::from_secs(secs);
    let mut file = ticks.and_then(|p| std::fs::OpenOptions::new().create(true).append(true).open(p).ok());
    while Instant::now() < end {
        if let Some(f) = file.as_mut() {
            let ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
            let _ = writeln!(f, "{ms}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
