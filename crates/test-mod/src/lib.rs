//! A mod for `scripts/test-suite.ps1`. It reads `behavior.txt` in its folder, one action per
//! line, and does them in order inside `tessera_mod_init`:
//!
//! `id <name>`            the id it logs under (first line)
//! `log <text>`           one log line
//! `sleep <ms>`           waits (a slow init)
//! `fail <code>`          returns <code> from init
//! `panic`                panics (aborts the process: what a crashing mod does)
//! `apitest`              checks the API it was handed, one `CHECK <name> PASS|FAIL` line each
//! `register <name>`      registers a table under <name>, logs the result
//! `expect <name>`        logs whether an interface <name> is there
//! `channel <name>`       serves <name>: answers `echo: <line>`
//! `crash <ms>`           after <ms>, writes to a bad address from a thread of its own
//! `settings`             logs its settings, as `tessera_sdk::settings` reads them
//! `signature <name>`     logs where the signature <name> of its signatures folder points

use std::ffi::{c_char, c_void, CStr, CString};
use std::fs;
use std::path::Path;

use tessera_sdk::{Api, TesseraApi, ABI_MINOR, ABI_VERSION};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

static TABLE: [u64; 2] = [0x7E57, 0x7E57];

fn check(api: &Api, name: &str, ok: bool, detail: String) {
    api.log(&format!("CHECK {name} {} {detail}", if ok { "PASS" } else { "FAIL" }));
}

unsafe fn apitest(api: &Api, raw: &TesseraApi) {
    check(api, "abi_version", raw.abi_version == ABI_VERSION, format!("{}", raw.abi_version));
    check(api, "abi_minor", api.abi_minor() == ABI_MINOR, format!("{}", api.abi_minor()));
    let game = api.game_id();
    check(api, "game_id", !game.is_empty(), game.clone());
    check(api, "game_version", api.game_version().as_deref() == Some("9.9.9.9"), format!("{:?}", api.game_version()));
    let (base, size) = api.module();
    let exe = GetModuleHandleW(std::ptr::null()) as usize;
    check(api, "module_base", base == exe && base != 0, format!("{base:#x} vs GetModuleHandle {exe:#x}"));
    check(api, "module_size", size > 0x1000, format!("{size:#x}"));
    // The PE header starts with "MZ" at the module's base.
    let mz = api.find_pattern("4D 5A");
    check(api, "find_pattern_mz", mz == Some(base), format!("{mz:x?}"));
    let wild = api.find_pattern("4D ?? 90");
    check(api, "find_pattern_wildcard", wild == Some(base), format!("{wild:x?}"));
    check(api, "find_pattern_malformed", api.find_pattern("4D ZZ").is_none(), String::new());
    check(api, "find_pattern_empty", api.find_pattern("").is_none(), String::new());
    check(api, "find_pattern_absent", api.find_pattern("DE AD BE EF DE AD BE EF 01 23 45 67 89 AB CD EF").is_none(), String::new());
    check(api, "find_pattern_null", (raw.find_pattern)(std::ptr::null()) == 0, String::new());
    // write_memory on a buffer of our own, then on read-only memory (our own code page).
    let mut buf = [0u8; 4];
    let ok = api.write_memory(buf.as_mut_ptr() as usize, &[1, 2, 3, 4]);
    check(api, "write_memory_rw", ok && buf == [1, 2, 3, 4], format!("{buf:?}"));
    static RO: [u8; 4] = [0; 4];
    let ro = std::ptr::addr_of!(RO) as usize;
    let ok = api.write_memory(ro, &[9]);
    let after = std::ptr::read_volatile(ro as *const u8);
    check(api, "write_memory_readonly_page", ok && after == 9, format!("written={ok} value={after}"));
    check(api, "write_memory_null_bytes", (raw.write_memory)(buf.as_mut_ptr() as usize, std::ptr::null(), 4) == 0, String::new());
    check(api, "write_memory_zero_len", (raw.write_memory)(buf.as_mut_ptr() as usize, buf.as_ptr().cast(), 0) == 0, String::new());
    (raw.log)(std::ptr::null(), std::ptr::null());
    check(api, "log_null_pointers", true, "survived".into());
    if api.abi_minor() < 1 {
        // An older host: the 1.1 fields are not there, nothing past the 1.0 struct is read.
        check(api, "old_host_safe_accessors", api.game_version().is_none() && api.get_interface("x").is_none(), String::new());
        return;
    }
    let name = format!("apitest.{}", std::process::id());
    let t = TABLE.as_ptr().cast::<c_void>();
    check(api, "register_interface", api.register_interface(&name, t), name.clone());
    check(api, "register_interface_duplicate", !api.register_interface(&name, t), String::new());
    check(api, "register_interface_whitespace", !api.register_interface("bad name", t), String::new());
    check(api, "register_interface_null_table", (raw.register_interface)(c"x.null".as_ptr(), std::ptr::null()) == 0, String::new());
    check(api, "get_interface", api.get_interface(&name) == Some(t), String::new());
    check(api, "get_interface_unknown", api.get_interface("no.such.interface").is_none(), String::new());
    check(api, "get_interface_null", (raw.get_interface)(std::ptr::null()).is_null(), String::new());
}

const CALLS: &str = "add(a, b) -> integer\ngreet(name) -> string, number\ntick(function) -> handle : calls it with 1, 2, 3... every 100 ms until released";

/// The ticks running, by handle.
static TICKS: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());

fn answer_call(a: &tessera_sdk::call::Args) -> Result<Vec<tessera_sdk::call::Value>, String> {
    use tessera_sdk::call::Value;
    Ok(match a.name {
        "add" => vec![Value::Int(a.int(0)? + a.int(1)?)],
        "greet" => vec![Value::Str(format!("hello {}", a.str(0)?)), Value::Float(0.5)],
        "tick" => {
            let f = a.function(0)?;
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let h = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            TICKS.lock().unwrap_or_else(|e| e.into_inner()).push(h);
            std::thread::spawn(move || {
                let mut n = 0;
                while TICKS.lock().unwrap_or_else(|e| e.into_inner()).contains(&h) {
                    n += 1;
                    // SAFETY: called until released, as the runtime expects.
                    unsafe { f.call(&[Value::Int(n)]) };
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            });
            vec![Value::Handle(h)]
        }
        other => return Err(format!("no function {other}")),
    })
}

fn release_tick(h: u64) -> bool {
    let mut t = TICKS.lock().unwrap_or_else(|e| e.into_inner());
    let n = t.len();
    t.retain(|x| *x != h);
    t.len() != n
}

/// # Safety
/// Called by the Tessera host.
#[no_mangle]
pub unsafe extern "C" fn tessera_mod_init(raw: *const TesseraApi, mod_dir: *const c_char) -> i32 {
    let dir = Path::new(&*CStr::from_ptr(mod_dir).to_string_lossy()).to_path_buf();
    let script = fs::read_to_string(dir.join("behavior.txt")).unwrap_or_default();
    let mut lines = script.lines().map(str::trim).filter(|l| !l.is_empty());
    let id = lines.clone().next().and_then(|l| l.strip_prefix("id ")).unwrap_or("test-mod").to_string();
    let Some(api) = Api::new(raw, &id) else { return 100 };
    for line in lines.by_ref() {
        let (cmd, arg) = line.split_once(' ').unwrap_or((line, ""));
        match cmd {
            "id" => {}
            "log" => api.log(arg),
            "sleep" => std::thread::sleep(std::time::Duration::from_millis(arg.parse().unwrap_or(0))),
            "fail" => return arg.parse().unwrap_or(1),
            "panic" => panic!("test-mod panics on purpose"),
            "apitest" => apitest(&api, &*raw),
            "register" => {
                let ok = api.register_interface(arg, TABLE.as_ptr().cast());
                api.log(&format!("register {arg}: {ok}"));
            }
            "expect" => api.log(&format!("expect {arg}: {}", api.get_interface(arg).is_some())),
            "channel" => {
                let r = tessera_sdk::channel::serve(arg, |l| format!("echo: {l}\n"));
                api.log(&format!("channel {arg}: {}", r.map_or_else(|e| e.to_string(), |_| "serving".into())));
            }
            "crash" => {
                let ms = arg.parse().unwrap_or(500);
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                    // An access violation in this mod's own code, on purpose.
                    std::ptr::write_volatile(std::hint::black_box(0x10usize) as *mut u8, 1);
                });
            }
            "settings" => {
                let s = tessera_sdk::settings::Settings::load(&dir);
                let all: Vec<String> = s.values.iter().map(|(k, v)| format!("{k}={v}")).collect();
                api.log(&format!("settings {} refused {}", all.join(" "), s.refused.len()));
            }
            "calls" => {
                // A library by name (tessera_sdk::call), for the script runtimes' tests.
                let r = tessera_sdk::call::serve(&api, arg, tessera_sdk::call::Handlers { describe: CALLS, call: answer_call, release: release_tick });
                api.log(&format!("calls {arg}: {}", r.map_or_else(|e| e, |_| "served".into())));
            }
            "signature" => match api.signature(&dir, arg) {
                Ok(at) => api.log(&format!("signature {arg} at +{:#x}", at - api.module().0)),
                Err(e) => api.log(&format!("signature {arg}: {e}")),
            },
            other => api.log(&format!("unknown action {other:?}")),
        }
    }
    let _ = CString::new("");
    0
}
