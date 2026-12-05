//! tessera_host.dll: loaded into the game by `tessera run`. In a thread of its own it reads
//! `session.txt` beside it, loads each mod that is on and made for this game, hands it the
//! API, then tells the loader the game may go on.

mod crash;
mod guard;
mod hook;
mod memory;
mod pause;

use std::ffi::{c_char, c_void, CStr, CString};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use tessera_sdk::plan::{self, Plan};
use tessera_sdk::{InitFn, Manifest, TesseraApi, ABI_MINOR, ABI_VERSION, INIT_SYMBOL};
use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HANDLE, HMODULE, TRUE};
use windows_sys::Win32::System::LibraryLoader::{DisableThreadLibraryCalls, GetModuleFileNameW, GetProcAddress, LoadLibraryExW, LOAD_WITH_ALTERED_SEARCH_PATH};
use windows_sys::Win32::System::Threading::{CreateThread, GetCurrentProcessId, OpenEventW, SetEvent, EVENT_MODIFY_STATE};

const DLL_PROCESS_ATTACH: u32 = 1;

static HOST_DIR: OnceLock<PathBuf> = OnceLock::new();
static LOG: Mutex<Option<File>> = Mutex::new(None);
static GAME: OnceLock<CString> = OnceLock::new();
static API: OnceLock<TesseraApi> = OnceLock::new();
static GAME_VERSION: OnceLock<CString> = OnceLock::new();
/// The thread that loaded this DLL (the loader's remote thread): waited for, never paused.
static LOADING_THREAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Interfaces mods registered: name, table. Never removed: a mod that registered one is never
/// replaced (other mods may hold its table).
static INTERFACES: Mutex<Vec<(String, usize)>> = Mutex::new(Vec::new());
/// `load_at` from the session, and the event its hook sets (or why it could not be armed).
static LOAD_AT: OnceLock<(String, Result<usize, String>)> = OnceLock::new();

/// The session file: the one the proxy DLL names (no tessera.exe running), else beside the host.
fn session_file() -> PathBuf {
    std::env::var_os("TESSERA_SESSION").map(PathBuf::from).unwrap_or_else(|| HOST_DIR.get().cloned().unwrap_or_default().join("session.txt"))
}

/// Id and version of the mods loaded so far, for `requires` and `breaks`.
static LOADED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
/// Id and module of the mods loaded, the latest copy last, for `reload`.
static MODULES: Mutex<Vec<(String, usize)>> = Mutex::new(Vec::new());

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub(crate) fn log_line(who: &str, message: &str) {
    log(who, message)
}

fn log(who: &str, message: &str) {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut log = LOG.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = log.as_mut() {
        let _ = writeln!(f, "{secs} [{who}] {message}");
        let _ = f.flush();
    }
}

unsafe extern "C" fn api_log(mod_id: *const c_char, message: *const c_char) {
    let text = |p: *const c_char| if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() };
    log(&text(mod_id), &text(message));
}

unsafe extern "C" fn api_find_pattern(pattern: *const c_char) -> usize {
    if pattern.is_null() {
        return 0;
    }
    let Some(pattern) = memory::parse_pattern(&CStr::from_ptr(pattern).to_string_lossy()) else { return 0 };
    let (base, size) = memory::main_module();
    memory::find(base, size, &pattern).unwrap_or(0)
}

unsafe extern "C" fn api_write_memory(address: usize, bytes: *const c_void, len: usize) -> i32 {
    if bytes.is_null() || len == 0 {
        return 0;
    }
    i32::from(memory::write(address, std::slice::from_raw_parts(bytes.cast(), len)))
}

unsafe extern "C" fn api_get_interface(name: *const c_char) -> *const c_void {
    if name.is_null() {
        return null();
    }
    let name = CStr::from_ptr(name).to_string_lossy();
    let list = INTERFACES.lock().unwrap_or_else(|e| e.into_inner());
    list.iter().find(|(n, _)| *n == name).map_or(null(), |&(_, t)| t as *const c_void)
}

unsafe extern "C" fn api_register_interface(name: *const c_char, table: *const c_void) -> i32 {
    if name.is_null() || table.is_null() {
        return 0;
    }
    let name = CStr::from_ptr(name).to_string_lossy().into_owned();
    if name.is_empty() || name.contains(char::is_whitespace) {
        return 0;
    }
    let mut list = INTERFACES.lock().unwrap_or_else(|e| e.into_inner());
    if list.iter().any(|(n, _)| *n == name) {
        drop(list);
        log("host", &format!("interface {name} is already registered; the second one is refused"));
        return 0;
    }
    list.push((name.clone(), table as usize));
    drop(list);
    log("host", &format!("interface {name} registered"));
    1
}

/// The folder of the game's executable.
fn game_exe_dir() -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    // SAFETY: a null module is the process's executable; the length is bounded by the buffer.
    let len = unsafe { GetModuleFileNameW(null_mut(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    PathBuf::from(String::from_utf16_lossy(&buf[..len])).parent().map(Path::to_path_buf)
}

/// The file version of the process's own executable.
fn game_version() -> Option<String> {
    let mut buf = [0u16; 1024];
    // SAFETY: a null module is the process's executable; the length is bounded by the buffer.
    let len = unsafe { GetModuleFileNameW(null_mut(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    tessera_sdk::version::file_version(Path::new(&String::from_utf16_lossy(&buf[..len])))
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(module: HMODULE, reason: u32, _reserved: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        DisableThreadLibraryCalls(module);
        let mut buf = [0u16; 1024];
        let len = GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) as usize;
        let path = PathBuf::from(String::from_utf16_lossy(&buf[..len]));
        let _ = HOST_DIR.set(path.parent().map(Path::to_path_buf).unwrap_or_default());
        LOADING_THREAD.store(windows_sys::Win32::System::Threading::GetCurrentThreadId(), std::sync::atomic::Ordering::SeqCst);
        // `load_at` is armed here, before the game's code can run on (a game started paused is
        // let go as soon as this DLL is in): only reading a file and patching a table, no loading.
        let session = fs::read_to_string(session_file()).unwrap_or_default();
        let spec = tessera_sdk::parse_manifest(&session).into_iter().find(|(k, _)| k == "load_at").map(|(_, v)| v).unwrap_or_default();
        if !spec.is_empty() {
            let base = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null()) as usize;
            let _ = LOAD_AT.set((spec.clone(), hook::arm(base, &spec).map(|h| h as usize)));
        }
        // Nothing heavy under the loader lock: the work is in a thread of its own.
        let thread = CreateThread(null(), 0, Some(worker), null(), 0, null_mut());
        if !thread.is_null() {
            CloseHandle(thread);
        }
    }
    TRUE
}

unsafe extern "system" fn worker(_: *mut c_void) -> u32 {
    let dir = HOST_DIR.get().cloned().unwrap_or_default();
    if let Ok(f) = OpenOptions::new().create(true).append(true).open(dir.join("tessera.log")) {
        *LOG.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
    }
    let session = fs::read_to_string(session_file()).unwrap_or_default();
    let fields = tessera_sdk::parse_manifest(&session);
    let get = |k: &str| fields.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()).unwrap_or_default();
    let game = get("game");
    // Tests only (session key `test_host_stall = before:<ms>` or `after:<ms>`): the host holds
    // still before pausing the game, or right after.
    let stall = |at: &str| {
        let v = get("test_host_stall");
        if let Some(ms) = v.strip_prefix(&format!("{at}:")).and_then(|m| m.parse::<u64>().ok()) {
            log("host", &format!("test stall {at} the pause: {ms} ms"));
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
    };
    stall("before");
    let mods = PathBuf::from(get("mods"));
    crash::install(dir.join("crashes"), &game);
    let blockers: Vec<String> = get("block").split(',').map(str::trim).filter(|b| !b.is_empty()).map(str::to_string).collect();
    let (base, size) = memory::main_module();
    let version = game_version();
    log(
        "host",
        &format!(
            "in pid {}, game {game} (file version {}), main module {base:#x} ({size:#x} bytes), mods {}",
            GetCurrentProcessId(),
            version.as_deref().unwrap_or("none"),
            mods.display()
        ),
    );

    // An anti-cheat already there: no mod is loaded at all.
    if let Some(b) = guard::found(&blockers) {
        log("host", &format!("{b} is running: no mod is loaded (anti-cheat ban guard)"));
        signal_ready();
        return 0;
    }

    let game_c = GAME.get_or_init(|| CString::new(game.clone()).unwrap_or_default());
    let version_c = GAME_VERSION.get_or_init(|| CString::new(version.clone().unwrap_or_default()).unwrap_or_default());
    let api = API.get_or_init(|| TesseraApi {
        abi_version: ABI_VERSION,
        game_id: game_c.as_ptr(),
        module_base: base,
        module_size: size,
        log: api_log,
        find_pattern: api_find_pattern,
        write_memory: api_write_memory,
        abi_minor: ABI_MINOR,
        game_version: version_c.as_ptr(),
        get_interface: api_get_interface,
        register_interface: api_register_interface,
    });
    // The thread that loaded this DLL holds the loader lock until it is done: let it finish
    // before pausing, or the mods' own loading would wait for it forever.
    let loading = LOADING_THREAD.load(std::sync::atomic::Ordering::SeqCst);
    let lt = windows_sys::Win32::System::Threading::OpenThread(windows_sys::Win32::System::Threading::THREAD_SYNCHRONIZE, 0, loading);
    if !lt.is_null() {
        windows_sys::Win32::System::Threading::WaitForSingleObject(lt, 5_000);
        CloseHandle(lt);
    }
    // `load_at`: wait for the game's first call to that function (armed in DllMain, hook.rs).
    let mut armed = false;
    match LOAD_AT.get() {
        Some((spec, Ok(fire))) => {
            armed = true;
            log("host", &format!("the mods load at the game's first call to {spec}"));
            if windows_sys::Win32::System::Threading::WaitForSingleObject(*fire as HANDLE, 120_000) != 0 {
                log("host", &format!("{spec} was not called within 120 s: the mods load now"));
            } else {
                log("host", &format!("the game called {spec}: it waits while the mods load"));
            }
        }
        Some((_, Err(e))) => log("host", &format!("load_at: {e}; the mods load now")),
        None => {}
    }
    // The game waits for its mods: paused by the host itself, resumed by it after the mods'
    // init, or by the watchdog after 20 s, whatever happens to tessera.exe meanwhile.
    let dog = pause::watchdog(20_000, || {
        signal("letgo");
        log("host", "the mods took more than 20 s: the game was let go before they all loaded");
    });
    let paused = pause::pause_others(&[loading, dog.tid]);
    log("host", &format!("game paused ({paused} threads) while the mods load"));
    stall("after");
    let loaded = load_mods(&mods, &game, api);
    dog.disarm();
    if armed {
        hook::done();
    }
    if pause::resume_all() {
        log("host", &format!("{loaded} mod(s) loaded; the game goes on"));
    } else {
        log("host", &format!("{loaded} mod(s) loaded (the game was already let go)"));
    }
    signal_ready();

    // `tessera load <mod folder>`: a mod into the running game.
    let (game_live, blockers_live) = (game.clone(), blockers.clone());
    let served = tessera_sdk::channel::serve("host", move |line| {
        let (command, path) = line.split_once(' ').unwrap_or((line, ""));
        if !matches!(command, "load" | "reload") || path.trim().is_empty() {
            return "commands: load <mod folder>, reload <mod folder>".into();
        }
        if let Some(b) = guard::found(&blockers_live) {
            return format!("{b} is running: nothing is loaded");
        }
        let dir = Path::new(path.trim());
        if command == "reload" {
            if let Err(e) = unsafe { unload_old(dir) } {
                log("host", &format!("(live) {e}"));
                return e;
            }
        }
        let r = unsafe { load_one(dir, &game_live, api, true) };
        let m = r.unwrap_or_else(|(LoadError::Refused(e) | LoadError::Waiting(e))| e);
        log("host", &format!("(live) {m}"));
        m
    });
    if let Err(e) = served {
        log("host", &format!("channel host: {e}; no live loading"));
    }

    if blockers.is_empty() {
        return 0;
    }
    log("host", &format!("ban guard on: the game closes if one of {} starts", blockers.join(", ")));
    guard::watch(blockers, |m| log("host", m))
}

/// Before `reload`: the mod's copy in the game undoes what it did (`tessera_mod_unload`, which
/// `tessera_sdk::mod_main!` writes). Its code stays mapped, never run again: a thread still
/// inside it would crash the game if it were let go of. Ok when there was no copy.
unsafe fn unload_old(dir: &Path) -> Result<(), String> {
    use windows_sys::Win32::System::ProcessStatus::{GetModuleInformation, MODULEINFO};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let text = fs::read_to_string(dir.join("manifest.txt")).map_err(|e| format!("{}: manifest.txt: {e}", dir.display()))?;
    let manifest = Manifest::parse(&text);
    let id = manifest.id.clone();
    if !tessera_sdk::runtime::is_dll(&manifest.entry) {
        // A script: its runtime drops it (releasing what it holds in the libraries).
        if !LOADED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(l, _)| *l == id) {
            return Ok(());
        }
        let Some(rt) = runtime_of(&manifest.entry) else { return Ok(()) };
        let id_c = CString::new(id.clone()).unwrap_or_default();
        return match (rt.unload)(id_c.as_ptr()) {
            0 => {
                LOADED.lock().unwrap_or_else(|e| e.into_inner()).retain(|(l, _)| *l != id);
                log("host", &format!("(live) {id}: the copy in the game stopped and undid its hooks"));
                Ok(())
            }
            code => Err(format!("{id}: its runtime did not stop it ({code}); restart the game")),
        };
    }
    let Some(module) = MODULES.lock().unwrap_or_else(|e| e.into_inner()).iter().rev().find(|(m, _)| *m == id).map(|m| m.1) else {
        return Ok(());
    };
    let mut info: MODULEINFO = std::mem::zeroed();
    GetModuleInformation(GetCurrentProcess(), module as HMODULE, &mut info, std::mem::size_of::<MODULEINFO>() as u32);
    let (base, size) = (info.lpBaseOfDll as usize, info.SizeOfImage as usize);
    if INTERFACES.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(_, t)| *t >= base && *t < base + size) {
        return Err(format!("{id} registered interfaces other mods may hold: it cannot be replaced in the running game; restart the game"));
    }
    let Some(unload) = GetProcAddress(module as HMODULE, c"tessera_mod_unload".as_ptr().cast()) else {
        return Err(format!("{id} has no tessera_mod_unload (mods made with tessera_sdk::mod_main! have one): restart the game to run the new build"));
    };
    let unload: unsafe extern "C" fn() -> i32 = std::mem::transmute(unload);
    match unload() {
        0 => {
            LOADED.lock().unwrap_or_else(|e| e.into_inner()).retain(|(l, _)| *l != id);
            MODULES.lock().unwrap_or_else(|e| e.into_inner()).retain(|(l, _)| *l != id);
            log("host", &format!("(live) {id}: the copy in the game stopped and undid its hooks"));
            Ok(())
        }
        code => Err(format!("{id}: the copy in the game did not stop cleanly (tessera_mod_unload returned {code}, the lines before say why); the new build was not loaded: restart the game")),
    }
}

/// Tells `tessera run` the mods are in (the game is already going on: the host resumed it).
unsafe fn signal_ready() {
    signal("ready");
}

/// Sets the loader's event `Local\tessera-<what>-<pid>`, if a loader is waiting on it.
fn signal(what: &str) {
    // SAFETY: NUL-terminated name; the handle is closed below.
    unsafe {
        let name = wide(&format!("Local\\tessera-{what}-{}", GetCurrentProcessId()));
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        if !event.is_null() {
            SetEvent(event);
            CloseHandle(event);
        }
    }
}

/// The ABI minor of this host, found by mods through the module their API functions live in:
/// a host older than 1.1 has no such export, so a mod knows not to read the 1.1 fields.
#[no_mangle]
pub extern "C" fn tessera_host_abi_minor() -> u32 {
    ABI_MINOR
}

unsafe fn load_mods(mods: &Path, game: &str, api: &'static TesseraApi) -> usize {
    if !mods.is_dir() {
        log("host", &format!("no mods folder at {}", mods.display()));
        return 0;
    }
    // What loads and in which order: dependencies and their versions, after/before, the newest
    // of two copies, bundled mods (tessera_sdk::plan).
    let version = GAME_VERSION.get().map(|v| v.to_string_lossy().into_owned()).filter(|v| !v.is_empty());
    // The game libraries a mod needs come from `<data>\libraries`.
    let libraries = mods.parent().map(|d| d.join(plan::LIBRARIES)).unwrap_or_default();
    let plan = Plan::new(plan::with_libraries(plan::candidates(mods), &libraries, game), game, version.as_deref(), ABI_MINOR);
    for (folder, why) in &plan.skipped {
        log("host", &format!("{folder}: {why}; skipped"));
    }
    for w in &plan.warnings {
        log("host", &format!("warning: {w}"));
    }
    let mut loaded = 0;
    for c in &plan.order {
        match load_one(&c.dir, game, api, false) {
            Ok(m) => {
                loaded += 1;
                log("host", &m);
            }
            Err(LoadError::Refused(m) | LoadError::Waiting(m)) => log("host", &m),
        }
    }
    loaded
}

/// Loads the mod in `dir`. `fresh`: from a copy of its DLL under a new name, so a mod rebuilt
/// since it was last loaded comes in as new code (Windows hands back a loaded DLL by path).
enum LoadError {
    /// Not loaded, for good.
    Refused(String),
    /// A mod it `requires` is not loaded (yet).
    Waiting(String),
}

impl From<String> for LoadError {
    fn from(m: String) -> Self {
        LoadError::Refused(m)
    }
}

unsafe fn load_one(dir: &Path, game: &str, api: &'static TesseraApi, fresh: bool) -> Result<String, LoadError> {
    let folder = dir.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let text = fs::read_to_string(dir.join("manifest.txt")).map_err(|_| format!("{folder}: no manifest.txt, skipped"))?;
    let m = Manifest::parse(&text);
    let game_version = GAME_VERSION.get().map(|v| v.to_string_lossy().into_owned()).filter(|v| !v.is_empty());
    if let Some(why) = m.refusal(game, game_version.as_deref(), ABI_MINOR) {
        return Err(format!("{folder}: {why}; skipped").into());
    }
    {
        // Checked again against what really loaded: a mod required may have failed its init,
        // and a mod loaded live meets the mods already in.
        let loaded = LOADED.lock().unwrap_or_else(|e| e.into_inner());
        if !fresh && loaded.iter().any(|(l, _)| *l == m.id) {
            return Err(format!("{folder}: a mod with id {} is already loaded; skipped", m.id).into());
        }
        let why = |id: &str| m.reason(id).map(|r| format!(" ({r})")).unwrap_or_default();
        for d in &m.requires {
            match loaded.iter().find(|(l, _)| *l == d.id) {
                None => return Err(LoadError::Waiting(format!("{folder}: needs {d}, which is not loaded{}; skipped", why(&d.id)))),
                Some((_, v)) if !d.accepts(v) => return Err(format!("{folder}: needs {d}, but {} {v} is loaded{}; skipped", d.id, why(&d.id)).into()),
                _ => {}
            }
        }
        for d in &m.breaks {
            if let Some((_, v)) = loaded.iter().find(|(l, v)| *l == d.id && d.accepts(v)) {
                return Err(format!("{folder}: cannot run beside {} {v}, loaded (breaks {d}){}; skipped", d.id, why(&d.id)).into());
            }
        }
    }
    let (id, entry) = (m.id.clone(), m.entry.clone());
    if !tessera_sdk::runtime::is_dll(&entry) {
        return load_script(dir, &m, api);
    }
    let mut path = dir.join(&entry);
    if fresh {
        let copies = dir.join(".loaded");
        let _ = fs::create_dir_all(&copies);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let copy = copies.join(format!("{stamp}-{entry}"));
        fs::copy(&path, &copy).map_err(|e| format!("{id}: {entry}: {e}"))?;
        path = copy;
    }
    if !path.is_file() {
        return Err(format!("{id}: {entry} did not load: it is not in {} (build the mod, then copy its DLL beside manifest.txt)", dir.display()).into());
    }
    let dll: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // The mod's own folder is searched for the DLLs it needs, before the game's.
    let module = LoadLibraryExW(dll.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH);
    if module.is_null() {
        let code = windows_sys::Win32::Foundation::GetLastError();
        let game_dir = game_exe_dir();
        let mut why = tessera_sdk::pe::diagnose(&path, game_dir.as_deref());
        if why.is_empty() {
            why.push("its DllMain refused to load, or a DLL it needs failed its own loading".into());
        }
        return Err(format!("{id}: {entry} did not load: Windows error {code} ({}); {}", tessera_sdk::pe::error_text(code), why.join("; ")).into());
    }
    crash::add_mod(&id, module);
    let Some(init) = GetProcAddress(module, INIT_SYMBOL.as_ptr()) else {
        return Err(format!("{id}: {entry} has no tessera_mod_init").into());
    };
    let init: InitFn = std::mem::transmute(init);
    let dir_c = CString::new(dir.to_string_lossy().into_owned()).unwrap_or_default();
    match init(api, dir_c.as_ptr()) {
        0 => {
            LOADED.lock().unwrap_or_else(|e| e.into_inner()).push((id.clone(), m.version.clone()));
            MODULES.lock().unwrap_or_else(|e| e.into_inner()).push((id.clone(), module as usize));
            if let Some(e) = tessera_sdk::settings::Settings::load(dir).refused.first() {
                log(&id, &format!("settings.txt: {e}"));
            }
            for e in &m.setting_errors {
                log(&id, &format!("manifest.txt: {e}"));
            }
            Ok(format!("{id} {} loaded", m.version))
        }
        code => Err(format!("{id}: tessera_mod_init returned {code}").into()),
    }
}

/// The runtime that runs `entry` (`runtime.lua`, ...), if it is loaded.
unsafe fn runtime_of(entry: &str) -> Option<&'static tessera_sdk::runtime::RuntimeV1> {
    let ext = tessera_sdk::runtime::extension(entry)?;
    let name = CString::new(format!("{}{ext}", tessera_sdk::runtime::PREFIX)).ok()?;
    let p = api_get_interface(name.as_ptr()) as *const tessera_sdk::runtime::RuntimeV1;
    // SAFETY: registered under runtime.<ext>, which promises RuntimeV1, alive for the process.
    p.as_ref().filter(|t| t.size as usize >= std::mem::size_of::<tessera_sdk::runtime::RuntimeV1>())
}

/// A mod that is not a DLL (a Lua script, a WebAssembly module): its runtime runs it.
unsafe fn load_script(dir: &Path, m: &Manifest, api: &'static TesseraApi) -> Result<String, LoadError> {
    let (id, entry) = (&m.id, &m.entry);
    if !dir.join(entry).is_file() {
        return Err(format!("{id}: {entry} is not in {}", dir.display()).into());
    }
    let lib = tessera_sdk::runtime::runtime_for(entry).unwrap_or("?");
    let Some(rt) = runtime_of(entry) else {
        return Err(format!("{id}: {entry} is run by {lib}, which is not loaded; skipped").into());
    };
    let dir_c = CString::new(dir.to_string_lossy().into_owned()).unwrap_or_default();
    match (rt.load)(api, dir_c.as_ptr()) {
        0 => {
            LOADED.lock().unwrap_or_else(|e| e.into_inner()).push((id.clone(), m.version.clone()));
            for e in &m.setting_errors {
                log(id, &format!("manifest.txt: {e}"));
            }
            Ok(format!("{id} {} loaded (run by {lib})", m.version))
        }
        code => Err(format!("{id}: {lib} did not start {entry} ({code}; the lines before say why)").into()),
    }
}
