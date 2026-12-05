//! cs2-lib: Counter-Strike 2's library for mod makers, brought by the official `cs2` preset
//! and loaded only when a mod `requires` it, into a game started with `-insecure`.
//!
//! It gives mods what is known for sure about the game, and nothing guessed:
//! - `create_interface`: the `CreateInterface` function the game's DLLs export (checked in
//!   the installed game's export tables), called as the public Source SDK declares it;
//! - `module`: where a game DLL is loaded;
//! - `console`: a console command and its output, through VConsole2 (the game started with
//!   `-tools`), with Tessera's own client of it (`crates/core/src/vconsole.rs`, checked
//!   against the game).
//!
//! Not here, because not known for sure: a per-frame callback, the schema system's virtual
//! functions, entity lists. They need the build's own layout, read by someone with the game.

#[path = "../dev/cs2.rs"]
mod cs2;
#[path = "../../../crates/core/src/vconsole.rs"]
mod vconsole;

use std::ffi::{c_char, c_void, CStr};
use std::time::Duration;

use cs2::Cs2V1;
use tessera_sdk::modkit::Mod;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::ProcessStatus::{GetModuleInformation, MODULEINFO};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// `-insecure` among the game's arguments: VAC is off for this run.
fn insecure(args: impl IntoIterator<Item = String>) -> bool {
    args.into_iter().skip(1).any(|a| a.eq_ignore_ascii_case("-insecure"))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The module `name` of this process, if loaded.
fn module_of(name: &str) -> Option<usize> {
    // SAFETY: NUL-terminated name; the handle is not counted (not freed by us).
    let h = unsafe { GetModuleHandleW(wide(name).as_ptr()) };
    (!h.is_null()).then_some(h as usize)
}

unsafe extern "C" fn create_interface(module: *const c_char, version: *const c_char) -> *mut c_void {
    if module.is_null() || version.is_null() {
        return std::ptr::null_mut();
    }
    let Some(h) = module_of(&CStr::from_ptr(module).to_string_lossy()) else { return std::ptr::null_mut() };
    let Some(f) = GetProcAddress(h as _, c"CreateInterface".as_ptr().cast()) else { return std::ptr::null_mut() };
    // The Source SDK's CreateInterfaceFn.
    let f: unsafe extern "C" fn(*const c_char, *mut i32) -> *mut c_void = std::mem::transmute(f);
    let mut code = 0i32;
    f(version, &mut code)
}

unsafe extern "C" fn module(name: *const c_char, size: *mut usize) -> usize {
    if name.is_null() {
        return 0;
    }
    let Some(h) = module_of(&CStr::from_ptr(name).to_string_lossy()) else { return 0 };
    let mut info: MODULEINFO = std::mem::zeroed();
    if GetModuleInformation(GetCurrentProcess(), h as _, &mut info, std::mem::size_of::<MODULEINFO>() as u32) == 0 {
        return 0;
    }
    if !size.is_null() {
        *size = info.SizeOfImage as usize;
    }
    info.lpBaseOfDll as usize
}

/// Writes `text` into `out` (NUL-terminated, cut to `cap`); the bytes written.
unsafe fn put(text: &str, out: *mut c_char, cap: usize) -> i64 {
    if out.is_null() || cap == 0 {
        return 0;
    }
    let n = text.len().min(cap - 1);
    std::ptr::copy_nonoverlapping(text.as_ptr(), out.cast::<u8>(), n);
    *out.add(n) = 0;
    n as i64
}

fn run(command: &str, window: Duration) -> Result<String, String> {
    let mut c = vconsole::Console::connect(vconsole::DEFAULT_PORT)?;
    c.skip_history(Duration::from_secs(5))?;
    c.send(command)?;
    let noise = |l: &str| l.chars().all(|ch| ch == '=') || l.starts_with("VConsole client connection from");
    Ok(c.output(window)?.into_iter().filter(|l| !noise(l)).collect::<Vec<_>>().join("\n"))
}

unsafe extern "C" fn console(command: *const c_char, window_ms: u32, out: *mut c_char, cap: usize) -> i64 {
    if command.is_null() {
        put("no command", out, cap);
        return -1;
    }
    let command = CStr::from_ptr(command).to_string_lossy().into_owned();
    match std::panic::catch_unwind(|| run(&command, Duration::from_millis(u64::from(window_ms)))) {
        Ok(Ok(text)) => put(&text, out, cap),
        Ok(Err(e)) => {
            put(&e, out, cap);
            -1
        }
        Err(_) => {
            put("cs2-lib: the console client panicked", out, cap);
            -1
        }
    }
}

static CS2_V1: Cs2V1 = Cs2V1 { size: std::mem::size_of::<Cs2V1>() as u32, create_interface, module, console };

// ---- call.cs2-lib: the same, by name, for every language (tessera_sdk::call) ----

/// One function per line: mod/describe.txt, also what `tessera libs` shows without the game.
const DESCRIBE_CALLS: &str = include_str!("../mod/describe.txt");

fn answer_call(a: &tessera_sdk::call::Args) -> Result<Vec<tessera_sdk::call::Value>, String> {
    use std::ffi::CString;
    use tessera_sdk::call::Value;
    let c = |i: usize| a.str(i).and_then(|s| CString::new(s).map_err(|_| format!("{}: argument {} has a NUL", a.name, i + 1)));
    Ok(match a.name {
        // SAFETY: NUL-terminated strings, alive through the call.
        "create_interface" => vec![Value::Int(unsafe { create_interface(c(0)?.as_ptr(), c(1)?.as_ptr()) } as i64)],
        "module" => {
            let mut size = 0usize;
            // SAFETY: as above; `size` is ours.
            let base = unsafe { module(c(0)?.as_ptr(), &mut size) };
            vec![Value::Int(base as i64), Value::Int(if base == 0 { 0 } else { size as i64 })]
        }
        "console" => {
            let ms = a.int_or(1, 1500)?.clamp(0, 60_000) as u64;
            vec![Value::Str(run(a.str(0)?, Duration::from_millis(ms))?)]
        }
        other => return Err(format!("cs2-lib has no function {other} (its functions: describe)")),
    })
}
fn start(m: &'static Mod) -> Result<(), String> {
    if !insecure(std::env::args()) {
        return Err("the game was not started with -insecure: VAC is on, and code in the game would get the account banned; off".into());
    }
    // SAFETY: a static of the right layout, alive for the process.
    if !unsafe { m.api().register_interface(cs2::NAME, &CS2_V1 as *const Cs2V1 as *const c_void) } {
        return Err(format!("{} is already registered: another copy of cs2-lib?", cs2::NAME));
    }
    tessera_sdk::call::serve(m.api(), "cs2-lib", tessera_sdk::call::Handlers { describe: DESCRIBE_CALLS, call: answer_call, release: |_| false })?;
    let seen: Vec<&str> = ["engine2.dll", "schemasystem.dll", "client.dll", "tier0.dll"].into_iter().filter(|d| module_of(d).is_some()).collect();
    m.log(format!("cs2.v1 offered (-insecure); loaded now: {}", if seen.is_empty() { "none of engine2, schemasystem, client, tier0".into() } else { seen.join(", ") }));
    Ok(())
}

tessera_sdk::mod_main!(start);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_insecure() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(insecure(args(&["cs2.exe", "-tools", "-INSECURE"])));
        assert!(!insecure(args(&["cs2.exe", "-tools"])));
        // The executable's own path does not count, nor a word that only contains it.
        assert!(!insecure(args(&["-insecure", "+map", "de_dust2"])));
        assert!(!insecure(args(&["cs2.exe", "-insecure2"])));
    }

    #[test]
    fn modules_and_interfaces() {
        unsafe {
            let mut size = 0usize;
            assert_ne!(module(c"kernel32.dll".as_ptr(), &mut size), 0);
            assert!(size > 0x1000);
            assert_eq!(module(c"no-such-module.dll".as_ptr(), &mut size), 0);
            // kernel32 exports no CreateInterface: null, nothing called.
            assert!(create_interface(c"kernel32.dll".as_ptr(), c"SchemaSystem_001".as_ptr()).is_null());
        }
        // The same by name.
        use tessera_sdk::call::{Args, Value};
        let v = answer_call(&Args { name: "module", values: &[Value::Str("kernel32.dll".into())] }).unwrap();
        assert!(matches!(v[..], [Value::Int(b), Value::Int(s)] if b != 0 && s > 0x1000));
        assert_eq!(answer_call(&Args { name: "module", values: &[Value::Str("no-such.dll".into())] }), Ok(vec![Value::Int(0), Value::Int(0)]));
        assert_eq!(answer_call(&Args { name: "create_interface", values: &[Value::Str("kernel32.dll".into()), Value::Str("X".into())] }), Ok(vec![Value::Int(0)]));
        assert!(answer_call(&Args { name: "module", values: &[] }).is_err());
    }

    #[test]
    fn console_without_game_says_why() {
        let mut out = [0 as c_char; 256];
        // Nothing listens on VConsole's port in a test (if a game with -tools runs, skip).
        if std::net::TcpStream::connect(("127.0.0.1", vconsole::DEFAULT_PORT)).is_ok() {
            return;
        }
        let n = unsafe { console(c"status".as_ptr(), 100, out.as_mut_ptr(), out.len()) };
        assert_eq!(n, -1);
        let text = unsafe { CStr::from_ptr(out.as_ptr()) }.to_string_lossy();
        assert!(text.contains("-tools"), "{text}");
    }
}
