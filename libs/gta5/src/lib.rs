//! gta5-lib: GTA V Enhanced's library for mod makers, brought by the official `gta5-enhanced`
//! preset and loaded only when a mod `requires` it. It gives mods what every GTA V mod needs
//! and the examples each did on their own:
//!
//! - a frame: functions run once per game frame on the game's script thread, where natives
//!   can be called (`gta5.v1`'s `on_frame`);
//! - natives by name, from `names-1158.16.txt` (OpenV, MIT), called with the game's own
//!   calling context (`call`), and through the game-independent `natives.v1` interface of
//!   the SDK.
//!
//! How the frame is had, as the `trainer` example does: the handler slot of one native in the
//! game's native table (data, not code) is pointed at the library's, which runs the frame
//! functions once per frame (told by GET_FRAME_COUNT) and then the game's handler. Which
//! native is a setting (`frame_native`): GET_FRAME_TIME by default; the `trainer` example
//! takes that same slot, so the two do not run together.
//!
//! GTA V Enhanced 1.0.1158.16 only (`builds` in the manifest, and the size of the game's
//! main module checked again here): the native table's place and the names file are that
//! build's.

#[path = "../dev/gta5.rs"]
mod gta5;
#[path = "../../../examples/random-ped/src/table.rs"]
mod table;

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use gta5::{FrameFn, Gta5V1};
use tessera_sdk::modkit::Mod;
use tessera_sdk::natives::{NativesV1, E_BAD_ARGS, E_UNAVAILABLE, E_UNKNOWN_NATIVE, NATIVES_V1, OK};

/// GTA5_Enhanced.exe 1.0.1158.16's main module, in memory.
const BUILD_IMAGE_SIZE: usize = 0x5b45200;
const BUILD: &CStr = c"1.0.1158.16";
const NAMES: &str = "names-1158.16.txt";
const FRAME_NATIVES: &[&str] = &["GET_FRAME_TIME", "GET_GAME_TIMER", "PLAYER_PED_ID"];

/// A native's call context (as the examples use it): the return words, the arguments.
#[repr(C)]
struct Ctx {
    ret: *mut u64,
    arg_count: u32,
    _pad: u32,
    args: *mut u64,
    data_count: i32,
    // Room for the vector fix-up data some natives write after the call.
    _data: [u32; 128],
}
type Handler = unsafe extern "C" fn(*mut Ctx);

/// The names file, read: by name, the handler's address; by hash, the same.
struct Table {
    by_name: HashMap<String, (u64, usize)>,
    by_hash: HashMap<u64, usize>,
}

static TABLE: OnceLock<Table> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static FRAME_COUNT: AtomicUsize = AtomicUsize::new(0);
static LAST_FRAME: AtomicU32 = AtomicU32::new(u32::MAX);
static HOOKED: AtomicBool = AtomicBool::new(false);
static DESCRIBE: OnceLock<CString> = OnceLock::new();
/// The frame functions, and a lock held while they run (so `off_frame` can wait for them).
static FRAME_FNS: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());
static RUNNING: Mutex<()> = Mutex::new(());

thread_local! {
    /// True while this thread runs the frame functions: natives may be called.
    static IN_FRAME: Cell<bool> = const { Cell::new(false) };
}

/// Reads `names-<build>.txt`: `NAME HASH HANDLER_RVA ...`, hex, `#` comments.
fn parse_names(text: &str, base: usize) -> Table {
    let mut by_name = HashMap::new();
    let mut by_hash = HashMap::new();
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let mut p = line.split_whitespace();
        if let (Some(name), Some(hash), Some(rva)) = (p.next(), p.next(), p.next()) {
            if let (Ok(hash), Ok(rva)) = (u64::from_str_radix(hash, 16), usize::from_str_radix(rva, 16)) {
                by_name.insert(name.to_string(), (hash, base + rva));
                by_hash.insert(hash, base + rva);
            }
        }
    }
    Table { by_name, by_hash }
}

/// # Safety
/// On the game's script thread, with the arguments the native expects.
unsafe fn call_raw(handler: usize, args: &[u64]) -> [u64; 3] {
    let mut ret = [0u64; 3];
    let mut a = [0u64; 32];
    a[..args.len()].copy_from_slice(args);
    let mut ctx = Ctx { ret: ret.as_mut_ptr(), arg_count: args.len() as u32, _pad: 0, args: a.as_mut_ptr(), data_count: 0, _data: [0; 128] };
    let f: Handler = std::mem::transmute(handler);
    f(&mut ctx);
    ret
}

/// Runs the frame functions (on the script thread).
fn run_frame() {
    let _running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    let fns = FRAME_FNS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    IN_FRAME.with(|f| f.set(true));
    for (f, user) in fns {
        // One taken off by an earlier function of this frame does not run.
        if !FRAME_FNS.lock().unwrap_or_else(|e| e.into_inner()).contains(&(f, user)) {
            continue;
        }
        // SAFETY: a function and its user value as added; it catches its own panics (the
        // gta5.rs wrapper does), a C one cannot panic.
        unsafe {
            let f: FrameFn = std::mem::transmute(f);
            f(user as *mut c_void);
        }
    }
    IN_FRAME.with(|f| f.set(false));
}

/// Stands in for the frame native's handler.
unsafe extern "C" fn detour(ctx: *mut Ctx) {
    let frame = call_raw(FRAME_COUNT.load(Ordering::Relaxed), &[])[0] as u32;
    if LAST_FRAME.swap(frame, Ordering::Relaxed) != frame {
        // A panic must not reach the game's code.
        let _ = std::panic::catch_unwind(run_frame);
    }
    let original: Handler = std::mem::transmute(ORIGINAL.load(Ordering::Relaxed));
    original(ctx);
}

// ---- gta5.v1 ----

unsafe extern "C" fn build() -> *const c_char {
    BUILD.as_ptr()
}

unsafe extern "C" fn on_frame(f: FrameFn, user: *mut c_void) -> i32 {
    let mut fns = FRAME_FNS.lock().unwrap_or_else(|e| e.into_inner());
    let key = (f as usize, user as usize);
    if fns.contains(&key) {
        return 0;
    }
    fns.push(key);
    1
}

unsafe extern "C" fn off_frame(f: FrameFn, user: *mut c_void) -> i32 {
    let key = (f as usize, user as usize);
    let was = {
        let mut fns = FRAME_FNS.lock().unwrap_or_else(|e| e.into_inner());
        let n = fns.len();
        fns.retain(|k| *k != key);
        fns.len() != n
    };
    // From another thread: waits for the frame under way to end.
    if !IN_FRAME.with(Cell::get) {
        drop(RUNNING.lock().unwrap_or_else(|e| e.into_inner()));
    }
    i32::from(was)
}

unsafe extern "C" fn handler(name: *const c_char) -> usize {
    if name.is_null() {
        return 0;
    }
    let name = CStr::from_ptr(name).to_string_lossy();
    TABLE.get().and_then(|t| t.by_name.get(name.as_ref())).map_or(0, |e| e.1)
}

unsafe extern "C" fn call(handler: usize, args: *const u64, nargs: usize, ret: *mut u64) -> i32 {
    if !IN_FRAME.with(Cell::get) || handler == 0 || nargs > 32 || ret.is_null() || (nargs > 0 && args.is_null()) {
        return -1;
    }
    let args = if nargs == 0 { &[][..] } else { std::slice::from_raw_parts(args, nargs) };
    let r = call_raw(handler, args);
    std::ptr::copy_nonoverlapping(r.as_ptr(), ret, 3);
    0
}

unsafe extern "C" fn joaat(name: *const c_char) -> u32 {
    if name.is_null() {
        return 0;
    }
    gta5::joaat(&CStr::from_ptr(name).to_string_lossy())
}

static GTA5_V1: Gta5V1 = Gta5V1 { size: std::mem::size_of::<Gta5V1>() as u32, build, on_frame, off_frame, handler, call, joaat };

// ---- natives.v1 ----

unsafe extern "C" fn status() -> i32 {
    if HOOKED.load(Ordering::SeqCst) {
        OK
    } else {
        E_UNAVAILABLE
    }
}

unsafe extern "C" fn describe() -> *const c_char {
    if HOOKED.load(Ordering::SeqCst) {
        DESCRIBE.get().map_or(c"gta5-lib".as_ptr(), |d| d.as_ptr())
    } else {
        c"gta5-lib: waiting for the game's native table (or the frame hook failed: see the log)".as_ptr()
    }
}

unsafe extern "C" fn resolve(name: *const c_char) -> u64 {
    if name.is_null() {
        return 0;
    }
    let name = CStr::from_ptr(name).to_string_lossy();
    TABLE.get().and_then(|t| t.by_name.get(name.as_ref())).map_or(0, |e| e.0)
}

unsafe extern "C" fn invoke(hash: u64, args: *const u64, nargs: usize, out: *mut u64, nout: usize) -> i32 {
    if !IN_FRAME.with(Cell::get) {
        return E_UNAVAILABLE;
    }
    let Some(&h) = TABLE.get().and_then(|t| t.by_hash.get(&hash)) else { return E_UNKNOWN_NATIVE };
    if nargs > 32 || nout > 3 || (nargs > 0 && args.is_null()) || (nout > 0 && out.is_null()) {
        return E_BAD_ARGS;
    }
    let args = if nargs == 0 { &[][..] } else { std::slice::from_raw_parts(args, nargs) };
    let r = call_raw(h, args);
    std::ptr::copy_nonoverlapping(r.as_ptr(), out, nout);
    OK
}

static NATIVES: NativesV1 = NativesV1 { size: std::mem::size_of::<NativesV1>() as u32, status, describe, resolve, invoke };

// ---- call.gta5-lib: the same, by name, for every language (tessera_sdk::call) ----

/// One function per line: mod/describe.txt, also what `tessera libs` shows without the game.
const DESCRIBE_CALLS: &str = include_str!("../mod/describe.txt");

/// The frame functions added by name, each with its handle.
static CALL_FRAME: Mutex<Vec<(u64, tessera_sdk::call::Function)>> = Mutex::new(Vec::new());
static NEXT_HANDLE: AtomicUsize = AtomicUsize::new(1);
static CALL_FRAME_ON: AtomicBool = AtomicBool::new(false);

/// The frame function that runs the functions added by name.
unsafe extern "C" fn call_frame(_: *mut c_void) {
    let fns = CALL_FRAME.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for (h, f) in fns {
        // One released by an earlier function of this frame does not run.
        if CALL_FRAME.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(x, _)| *x == h) {
            f.call(&[]);
        }
    }
}

/// A native's 64-bit arguments from values; texts kept alive in `keep` through the call.
fn native_args(a: &tessera_sdk::call::Args, keep: &mut Vec<CString>) -> Result<Vec<u64>, String> {
    use tessera_sdk::call::Value;
    if a.len() > 33 {
        return Err(format!("{}: more than 32 arguments", a.name));
    }
    let mut words = Vec::new();
    for (i, v) in a.values.iter().enumerate().skip(1) {
        words.push(match v {
            Value::Nil => 0,
            Value::Bool(b) => gta5::bool(*b),
            Value::Int(x) => *x as u64,
            Value::Float(x) => gta5::float(*x as f32),
            Value::Handle(h) => *h,
            Value::Str(s) => {
                keep.push(CString::new(s.as_str()).map_err(|_| format!("{}: argument {} has a NUL", a.name, i + 1))?);
                keep.last().map_or(0, |c| c.as_ptr() as u64)
            }
            Value::Function(_) => return Err(format!("{}: argument {}: a native takes no function", a.name, i + 1)),
        });
    }
    Ok(words)
}

fn native_by_name(a: &tessera_sdk::call::Args) -> Result<[u64; 3], String> {
    let name = a.str(0)?;
    let c = CString::new(name).map_err(|_| "a native's name has no NUL".to_string())?;
    // SAFETY: NUL-terminated.
    let h = unsafe { handler(c.as_ptr()) };
    if h == 0 {
        return Err(format!("{name}: no native of that name in this build"));
    }
    let mut keep = Vec::new();
    let args = native_args(a, &mut keep)?;
    let mut ret = [0u64; 3];
    // SAFETY: sized buffers; `call` refuses outside a frame.
    if unsafe { call(h, args.as_ptr(), args.len(), ret.as_mut_ptr()) } != 0 {
        return Err(format!("{name}: natives are called from an on_frame function only"));
    }
    Ok(ret)
}

fn answer_call(a: &tessera_sdk::call::Args) -> Result<Vec<tessera_sdk::call::Value>, String> {
    use tessera_sdk::call::Value;
    Ok(match a.name {
        "build" => vec![Value::Str(BUILD.to_string_lossy().into_owned())],
        "joaat" => vec![Value::Int(i64::from(gta5::joaat(a.str(0)?)))],
        "native" => vec![Value::Int(native_by_name(a)?[0] as i64)],
        "native_float" => vec![Value::Float(f64::from(gta5::as_float(native_by_name(a)?[0])))],
        "native_bool" => vec![Value::Bool(native_by_name(a)?[0] as u32 != 0)],
        "native_vector" => {
            let (x, y, z) = gta5::vector(&native_by_name(a)?);
            vec![Value::Float(f64::from(x)), Value::Float(f64::from(y)), Value::Float(f64::from(z))]
        }
        "native_string" => {
            let p = native_by_name(a)?[0] as usize as *const c_char;
            // SAFETY: the native returns a NUL-terminated text, or null.
            vec![if p.is_null() { Value::Nil } else { Value::Str(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()) }]
        }
        "native_raw" => native_by_name(a)?.iter().map(|w| Value::Int(*w as i64)).collect(),
        "as_float" => vec![Value::Float(f64::from(gta5::as_float(a.int(0)? as u64)))],
        "on_frame" => {
            let f = a.function(0)?;
            if !CALL_FRAME_ON.swap(true, Ordering::SeqCst) {
                // SAFETY: a static function, added once for the process.
                unsafe { on_frame(call_frame, std::ptr::null_mut()) };
            }
            let h = NEXT_HANDLE.fetch_add(1, Ordering::SeqCst) as u64;
            CALL_FRAME.lock().unwrap_or_else(|e| e.into_inner()).push((h, f));
            vec![Value::Handle(h)]
        }
        "off_frame" => vec![Value::Bool(release_call(a.handle(0)?))],
        other => return Err(format!("gta5-lib has no function {other} (its functions: describe)")),
    })
}

/// Takes a frame function added by name off. It may still run once if a frame is under way
/// on the script thread (the caller keeps what it needs until then).
fn release_call(handle: u64) -> bool {
    let mut fns = CALL_FRAME.lock().unwrap_or_else(|e| e.into_inner());
    let n = fns.len();
    fns.retain(|(h, _)| *h != handle);
    fns.len() != n
}

/// Points the frame native's slot at [`detour`], once the game has filled its native table.
fn hook_frame(m: &'static Mod, base: usize, native: &str) {
    let Some(table) = TABLE.get() else { return };
    let (Some(&(_, target)), Some(&(_, count))) = (table.by_name.get(native), table.by_name.get("GET_FRAME_COUNT")) else {
        m.log(format!("{native} or GET_FRAME_COUNT is not in {NAMES}: no frame"));
        return;
    };
    FRAME_COUNT.store(count, Ordering::SeqCst);
    let started = Instant::now();
    while !m.stopping() {
        if let Some(slots) = table::slots(base) {
            if slots.len() > 6000 {
                let hits: Vec<usize> = slots.iter().filter(|(_, h)| *h == target).map(|(s, _)| *s).collect();
                if hits.len() != 1 {
                    m.log(format!("{native}'s handler is in {} slots of the native table (1 expected; another mod took it?): no frame", hits.len()));
                    return;
                }
                // SAFETY: an aligned pointer-sized slot of the table, holding `target`.
                match unsafe { m.hook_slot(hits[0], detour as *const () as usize) } {
                    Ok(original) => {
                        ORIGINAL.store(original, Ordering::SeqCst);
                        let _ = DESCRIBE.set(CString::new(format!("gta5-lib: GTA V Enhanced 1.0.1158.16, {} natives by name, frame on {native}", table.by_name.len())).unwrap_or_default());
                        HOOKED.store(true, Ordering::SeqCst);
                        m.log(format!("frame on {native}: mods' on_frame functions run, natives can be called"));
                    }
                    Err(e) => m.log(format!("frame hook on {native}: {e}")),
                }
                return;
            }
        }
        if started.elapsed() > Duration::from_secs(300) {
            m.log("the game's native table is not filled after 300 s: no frame");
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn start(m: &'static Mod) -> Result<(), String> {
    let (base, size) = m.api().module();
    if size != BUILD_IMAGE_SIZE {
        return Err(format!("made for GTA V Enhanced 1.0.1158.16 (main module of {BUILD_IMAGE_SIZE:#x} bytes), this one is {size:#x}: off"));
    }
    let names = std::fs::read_to_string(m.dir().join(NAMES)).map_err(|e| format!("{NAMES}: {e}"))?;
    let table = parse_names(&names, base);
    if table.by_name.len() < 6000 {
        return Err(format!("{NAMES} has {} natives (6000 and more expected): damaged?", table.by_name.len()));
    }
    let count = table.by_name.len();
    let _ = TABLE.set(table);
    // SAFETY: statics of the right layouts, alive for the process.
    unsafe {
        if !m.api().register_interface(gta5::NAME, &GTA5_V1 as *const Gta5V1 as *const c_void) {
            return Err(format!("{} is already registered: another copy of gta5-lib?", gta5::NAME));
        }
        if !m.api().register_interface(NATIVES_V1, &NATIVES as *const NativesV1 as *const c_void) {
            m.log("natives.v1 is already registered by another mod: only gta5.v1 is offered");
        }
    }
    tessera_sdk::call::serve(m.api(), "gta5-lib", tessera_sdk::call::Handlers { describe: DESCRIBE_CALLS, call: answer_call, release: release_call })?;
    let native = m.settings().get("frame_native").unwrap_or("GET_FRAME_TIME").to_string();
    if !FRAME_NATIVES.contains(&native.as_str()) {
        return Err(format!("frame_native = {native}: one of {}", FRAME_NATIVES.join(", ")));
    }
    m.log(format!("{count} natives by name; the frame comes once the game's native table is filled"));
    m.thread("frame hook", move |m| hook_frame(m, base, &native));
    Ok(())
}

tessera_sdk::mod_main!(start);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_hashes() {
        let t = parse_names("# comment\nABSF 73D57CFFDD12C355 1d61af0 float float float (float value)\nBAD line\n", 0x1000);
        assert_eq!(t.by_name["ABSF"], (0x73D57CFFDD12C355, 0x1000 + 0x1d61af0));
        assert_eq!(t.by_hash[&0x73D57CFFDD12C355], 0x1000 + 0x1d61af0);
        assert_eq!(t.by_name.len(), 1);
        // Known model hashes: Franklin, Michael, Trevor.
        assert_eq!(gta5::joaat("player_one"), 0x9B22DBAF);
        assert_eq!(gta5::joaat("player_zero"), 0x0D7114C9);
        assert_eq!(gta5::joaat("PLAYER_TWO"), 0x9B810FA2);
    }

    static SEEN: AtomicU32 = AtomicU32::new(0);
    unsafe extern "C" fn count(user: *mut c_void) {
        SEEN.fetch_add(user as u32, Ordering::SeqCst);
        // Natives may be called here, and only here.
        let mut ret = [0u64; 3];
        assert_eq!(call(answer as *const () as usize, std::ptr::null(), 0, ret.as_mut_ptr()), 0);
        assert_eq!(ret[0], 42);
    }
    unsafe extern "C" fn answer(ctx: *mut Ctx) {
        *(*ctx).ret = 42;
    }

    /// The frame is the process's: tests that run it go one at a time.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    #[test]
    fn frame_functions() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            assert_eq!(on_frame(count, 1 as *mut c_void), 1);
            assert_eq!(on_frame(count, 1 as *mut c_void), 0, "added once only");
            assert_eq!(on_frame(count, 10 as *mut c_void), 1);
            run_frame();
            assert_eq!(SEEN.load(Ordering::SeqCst), 11);
            assert_eq!(off_frame(count, 1 as *mut c_void), 1);
            run_frame();
            assert_eq!(SEEN.load(Ordering::SeqCst), 21);
            assert_eq!(off_frame(count, 10 as *mut c_void), 1);
            assert_eq!(off_frame(count, 10 as *mut c_void), 0);
            // Outside a frame: refused, nothing called.
            let mut ret = [0u64; 3];
            assert_eq!(call(answer as *const () as usize, std::ptr::null(), 0, ret.as_mut_ptr()), -1);
            assert_eq!(invoke(1, std::ptr::null(), 0, ret.as_mut_ptr(), 3), E_UNAVAILABLE);
        }
    }

    static CALLED: AtomicU32 = AtomicU32::new(0);
    unsafe extern "C" fn by_name(_: *mut c_void, _: *const tessera_sdk::call::RawValue, _: usize) -> i32 {
        CALLED.fetch_add(1, Ordering::SeqCst);
        0
    }

    #[test]
    fn calls_by_name() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        use tessera_sdk::call::{Args, Function, Value};
        let ask = |name: &str, values: &[Value]| answer_call(&Args { name, values });
        assert_eq!(ask("joaat", &[Value::Str("player_one".into())]), Ok(vec![Value::Int(0x9B22DBAF)]));
        assert_eq!(ask("as_float", &[Value::Int(i64::from(1.5f32.to_bits()))]), Ok(vec![Value::Float(1.5)]));
        assert!(ask("nothing", &[]).is_err());
        // Natives: arguments to words; outside a frame, refused.
        let mut keep = Vec::new();
        let words = native_args(&Args { name: "X", values: &[Value::Str("X".into()), Value::Int(-1), Value::Float(2.0), Value::Bool(true), Value::Str("hi".into())] }, &mut keep).unwrap();
        assert_eq!(&words[..3], &[u64::MAX, u64::from(2.0f32.to_bits()), 1]);
        assert_eq!(unsafe { CStr::from_ptr(words[3] as *const c_char) }.to_str(), Ok("hi"));
        // A frame function by name: runs each frame until released.
        let Ok(v) = ask("on_frame", &[Value::Function(Function { f: by_name as *const () as usize, user: 0 })]) else { panic!() };
        let Value::Handle(h) = v[0] else { panic!() };
        run_frame();
        run_frame();
        assert_eq!(CALLED.load(Ordering::SeqCst), 2);
        assert_eq!(ask("off_frame", &[Value::Handle(h)]), Ok(vec![Value::Bool(true)]));
        run_frame();
        assert_eq!(CALLED.load(Ordering::SeqCst), 2);
        assert!(!release_call(h));
    }
}
