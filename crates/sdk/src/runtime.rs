//! Mods that are not DLLs: a script (`entry = main.lua`) or a WebAssembly module
//! (`entry = mod.wasm`, from any language that compiles to it) is run by a runtime, a library
//! that comes with Tessera. The mod needs it as if it said `requires = lua-lib`: the runtime is
//! loaded first, and only when such a mod is there.
//!
//! The runtime publishes a [`RuntimeV1`] under `runtime.<extension>`; the host hands it each
//! mod of that extension. A runtime gives its mods every library's calls ([`crate::call`]).

use std::ffi::{c_char, c_void};

/// The prefix of a runtime's table: `runtime.lua`.
pub const PREFIX: &str = "runtime.";

/// Entry extensions and the runtime library that runs them.
pub const RUNTIMES: &[(&str, &str)] = &[("lua", "lua-lib"), ("wasm", "wasm-lib")];

/// The runtime library for `entry`, `None` for a DLL (or an extension no runtime takes).
pub fn runtime_for(entry: &str) -> Option<&'static str> {
    let ext = extension(entry)?;
    RUNTIMES.iter().find(|(e, _)| *e == ext).map(|(_, lib)| *lib)
}

/// The entry's extension, lowercase.
pub fn extension(entry: &str) -> Option<String> {
    let (_, ext) = entry.rsplit_once('.')?;
    Some(ext.to_ascii_lowercase())
}

/// Whether the host loads `entry` itself (a DLL).
pub fn is_dll(entry: &str) -> bool {
    extension(entry).as_deref() == Some("dll")
}

/// What a runtime publishes under `runtime.<extension>`.
#[repr(C)]
pub struct RuntimeV1 {
    pub size: u32,
    /// Starts the mod in `mod_dir` (its manifest read by the runtime), with the host's API.
    /// 0 when it started; otherwise the runtime has logged why.
    pub load: unsafe extern "C" fn(api: *const crate::TesseraApi, mod_dir: *const c_char) -> i32,
    /// Stops mod `id`: its functions are released from every library, its threads end, its
    /// state is dropped. 0 when it stopped (or was not running).
    pub unload: unsafe extern "C" fn(id: *const c_char) -> i32,
}

/// Publishes a runtime for `extension`.
///
/// # Safety
/// `table` must be a static.
pub unsafe fn register(api: &crate::Api, extension: &str, table: &'static RuntimeV1) -> bool {
    api.register_interface(&format!("{PREFIX}{extension}"), table as *const RuntimeV1 as *const c_void)
}

// ---- what every runtime does for its mods ----

use crate::call::{Library, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A mod a runtime runs. Made once per load and never freed (a function the mod gave a
/// library may still be called once while it stops); [`Script::alive`] says whether it runs.
pub struct Script {
    pub id: String,
    pub dir: PathBuf,
    pub manifest: crate::Manifest,
    api: crate::Api<'static>,
    alive: AtomicBool,
    /// Handles the mod got from libraries, released when it stops.
    held: Mutex<Vec<(Library, u64)>>,
    served: Mutex<Vec<crate::channel::Served>>,
    unloads: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

static SCRIPTS: Mutex<Vec<&'static Script>> = Mutex::new(Vec::new());

impl Script {
    /// The mod in `dir`, with the host's API.
    ///
    /// # Safety
    /// `raw` and `dir` as the host passes them to [`RuntimeV1::load`].
    pub unsafe fn new(raw: *const crate::TesseraApi, dir: *const c_char) -> Result<&'static Script, String> {
        if dir.is_null() {
            return Err("no folder".into());
        }
        let dir = PathBuf::from(std::ffi::CStr::from_ptr(dir).to_string_lossy().into_owned());
        let text = std::fs::read_to_string(dir.join("manifest.txt")).map_err(|e| format!("{}: manifest.txt: {e}", dir.display()))?;
        let manifest = crate::Manifest::parse(&text);
        let api = crate::Api::new(raw, &manifest.id).ok_or("the host's API is not one this runtime knows")?;
        let mut all = SCRIPTS.lock().unwrap_or_else(|e| e.into_inner());
        if all.iter().any(|s| s.id == manifest.id && s.alive()) {
            return Err(format!("{} is already running", manifest.id));
        }
        let s: &'static Script = Box::leak(Box::new(Script {
            id: manifest.id.clone(),
            dir,
            manifest,
            api,
            alive: AtomicBool::new(true),
            held: Mutex::new(Vec::new()),
            served: Mutex::new(Vec::new()),
            unloads: Mutex::new(Vec::new()),
        }));
        all.push(s);
        Ok(s)
    }

    /// The running mod `id`.
    pub fn find(id: &str) -> Option<&'static Script> {
        SCRIPTS.lock().unwrap_or_else(|e| e.into_inner()).iter().rev().find(|s| s.id == id && s.alive()).copied()
    }

    pub fn api(&self) -> &crate::Api<'static> {
        &self.api
    }

    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub fn log(&self, message: impl AsRef<str>) {
        self.api.log(message.as_ref());
    }

    /// The entry file's path.
    pub fn entry(&self) -> PathBuf {
        self.dir.join(&self.manifest.entry)
    }

    pub fn settings(&self) -> crate::settings::Settings {
        crate::settings::Settings::load(&self.dir)
    }

    /// Library `id`'s calls (`gta5-lib`), if it is loaded.
    pub fn library(&self, id: &str) -> Result<Library, String> {
        Library::get(&self.api, id).ok_or_else(|| {
            if self.manifest.requires.iter().any(|d| d.id == id) {
                format!("{id} is not loaded")
            } else {
                format!("{id} is not loaded: add `requires = {id}` to manifest.txt")
            }
        })
    }

    /// Calls `name` of `lib`; the handles it gives are released when the mod stops.
    pub fn call(&self, lib: &Library, name: &str, args: &[Value]) -> Result<Vec<Value>, String> {
        if !self.alive() {
            return Err(format!("{} is stopping", self.id));
        }
        // Every library: what it offers, one function per line.
        if name == "describe" {
            return Ok(vec![Value::Str(lib.describe())]);
        }
        let out = lib.call(name, args)?;
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        for v in &out {
            if let Value::Handle(h) = v {
                held.push((*lib, *h));
            }
        }
        Ok(out)
    }

    /// Runs `f` every `period` on a thread of its own, until the mod stops or `f` says false.
    pub fn every(&'static self, period: Duration, mut f: impl FnMut() -> bool + Send + 'static) {
        let period = period.max(Duration::from_millis(1));
        std::thread::spawn(move || {
            let mut next = Instant::now() + period;
            while self.alive() {
                let now = Instant::now();
                if now < next {
                    std::thread::sleep((next - now).min(Duration::from_millis(50)));
                    continue;
                }
                next += period;
                if !self.alive() || !f() {
                    break;
                }
            }
        });
    }

    /// Answers `tessera send <id> ...` (one channel per mod, named by its id).
    pub fn serve(&'static self, handle: impl Fn(&str) -> String + Send + Sync + 'static) -> Result<(), String> {
        let served = crate::channel::serve_until(&self.id, move |line| if self.alive() { handle(line) } else { format!("{} is stopping", self.id) })
            .map_err(|e| format!("channel {}: {e}", self.id))?;
        self.served.lock().unwrap_or_else(|e| e.into_inner()).push(served);
        Ok(())
    }

    /// Runs `f` when the mod stops (before its handles are released).
    pub fn on_unload(&self, f: impl FnOnce() + Send + 'static) {
        self.unloads.lock().unwrap_or_else(|e| e.into_inner()).push(Box::new(f));
    }

    /// Stops it: nothing of it runs again (its timers end, its functions in the libraries are
    /// released, its channel closes).
    pub fn stop(&self) {
        if !self.alive.swap(false, Ordering::SeqCst) {
            return;
        }
        let unloads = std::mem::take(&mut *self.unloads.lock().unwrap_or_else(|e| e.into_inner()));
        for f in unloads.into_iter().rev() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        }
        let held = std::mem::take(&mut *self.held.lock().unwrap_or_else(|e| e.into_inner()));
        for (lib, h) in held {
            lib.release(h);
        }
        let served = std::mem::take(&mut *self.served.lock().unwrap_or_else(|e| e.into_inner()));
        for s in served {
            s.stop(Duration::from_secs(2));
        }
    }
}

/// Stops the running mod `id` (for [`RuntimeV1::unload`]): 0 when stopped or not running.
///
/// # Safety
/// `id` NUL-terminated, or null.
pub unsafe fn unload(id: *const c_char) -> i32 {
    if id.is_null() {
        return 1;
    }
    let id = std::ffi::CStr::from_ptr(id).to_string_lossy();
    if let Some(s) = Script::find(&id) {
        s.stop();
        s.log("stopped");
    }
    0
}

/// The entry, read (a script's text, a module's bytes).
pub fn read_entry(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtimes_by_extension() {
        assert_eq!(runtime_for("main.lua"), Some("lua-lib"));
        assert_eq!(runtime_for("Mod.WASM"), Some("wasm-lib"));
        assert_eq!(runtime_for("hello.dll"), None);
        assert_eq!(runtime_for("noext"), None);
        assert!(is_dll("x.DLL"));
        assert!(!is_dll("x.lua"));
    }
}
