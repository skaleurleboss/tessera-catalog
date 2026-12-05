//! The scaffolding of a mod written in Rust, so that a mod is only what it does:
//!
//! ```ignore
//! use tessera_sdk::modkit::Mod;
//!
//! fn start(m: &'static Mod) -> Result<(), String> {
//!     m.log(format!("hello from {}", m.api().game_id()));
//!     let speed = m.settings().float("speed").unwrap_or(1.0);
//!     m.every(std::time::Duration::from_secs(1), move |m| m.log(format!("speed {speed}")));
//!     Ok(())
//! }
//! tessera_sdk::mod_main!(start);
//! ```
//!
//! [`mod_main!`](crate::mod_main) writes `tessera_mod_init`: the id comes from the mod's
//! `manifest.txt`, a panic is written to the log instead of ending the game, and an error
//! returned by the start function is logged and the mod's hooks are taken off. It also writes
//! `tessera_mod_unload`, which lets `tessera dev` (and the host's `reload`) replace the mod in
//! the running game: the hooks made through [`Mod`] are taken off, the threads started
//! through it stopped, the channels it serves closed. What a mod did by other means (a raw
//! `write_memory`, a thread of its own) it must undo in [`Mod::on_unload`].

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::channel::{self, Served};
use crate::hook::Hook;
use crate::settings::Settings;
use crate::{Api, Manifest, TesseraApi};

/// This mod (each mod's DLL has its own copy of the SDK, so its own).
static THIS: OnceLock<Mod> = OnceLock::new();

/// What a mod gets: the host's API, its folder, its manifest, and the hooks, threads and
/// channels it can be unloaded without leaving behind.
pub struct Mod {
    api: Api<'static>,
    dir: PathBuf,
    manifest: Manifest,
    stopping: AtomicBool,
    hooks: Mutex<Vec<Hook>>,
    threads: Mutex<Vec<(String, JoinHandle<()>)>>,
    channels: Mutex<Vec<(String, Served)>>,
    on_unload: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

/// This mod, once `tessera_mod_init` has run.
pub fn this() -> Option<&'static Mod> {
    THIS.get()
}

/// Runs `f`; a panic in it is logged (with `what`) and gives `None`. For the body of a
/// detour or any function the game calls: a panic must not cross into the game's code.
pub fn guard<R>(what: &str, f: impl FnOnce() -> R) -> Option<R> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => Some(r),
        Err(_) => {
            if let Some(m) = this() {
                m.log(format!("{what}: stopped by a panic (the line before says where)"));
            }
            None
        }
    }
}

impl Mod {
    pub fn api(&self) -> &Api<'static> {
        &self.api
    }

    /// The `id` of the manifest.
    pub fn id(&self) -> &str {
        &self.manifest.id
    }

    /// The mod's folder: its manifest, its settings, its data.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn log(&self, message: impl AsRef<str>) {
        self.api.log(message.as_ref());
    }

    /// The values of the `setting.*` lines of the manifest, as saved in `settings.txt` (read
    /// again at each call: the app may have changed them).
    pub fn settings(&self) -> Settings {
        Settings::load(&self.dir)
    }

    /// An address from the mod's `signatures/` files, for the running game and version.
    pub fn signature(&self, name: &str) -> Result<usize, String> {
        self.api.signature(&self.dir, name)
    }

    /// True once the mod is being unloaded: loops started with [`Mod::thread`] must end.
    pub fn stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    fn keep(&self, h: Hook) -> usize {
        let original = h.original();
        self.hooks.lock().unwrap_or_else(|e| e.into_inner()).push(h);
        original
    }

    /// [`Hook::inline`], taken off when the mod is unloaded. Gives the original.
    ///
    /// # Safety
    /// As [`Hook::inline`].
    pub unsafe fn hook_inline(&self, target: usize, detour: usize) -> Result<usize, String> {
        Hook::inline(target, detour).map(|h| self.keep(h))
    }

    /// [`Hook::import`] on the game's main module, taken off when the mod is unloaded.
    ///
    /// # Safety
    /// As [`Hook::import`].
    pub unsafe fn hook_import(&self, dll: &str, function: &str, detour: usize) -> Result<usize, String> {
        Hook::import(self.api.module().0, dll, function, detour).map(|h| self.keep(h))
    }

    /// [`Hook::slot`], taken off when the mod is unloaded.
    ///
    /// # Safety
    /// As [`Hook::slot`].
    pub unsafe fn hook_slot(&self, address: usize, detour: usize) -> Result<usize, String> {
        Hook::slot(address, detour).map(|h| self.keep(h))
    }

    /// [`Hook::vtable`], taken off when the mod is unloaded.
    ///
    /// # Safety
    /// As [`Hook::vtable`].
    pub unsafe fn hook_vtable(&self, object: usize, index: usize, detour: usize) -> Result<usize, String> {
        Hook::vtable(object, index, detour).map(|h| self.keep(h))
    }

    /// Runs `f` on a thread of its own, a panic logged; `f` must return once
    /// [`Mod::stopping`] is true (the unload waits for it).
    pub fn thread(&'static self, name: &str, f: impl FnOnce(&'static Mod) + Send + 'static) {
        let what = format!("thread {name}");
        let t = std::thread::spawn(move || {
            guard(&what, || f(self));
        });
        self.threads.lock().unwrap_or_else(|e| e.into_inner()).push((name.to_string(), t));
    }

    /// Calls `f` every `period` on a thread of its own, until the mod is unloaded.
    pub fn every(&'static self, period: Duration, mut f: impl FnMut(&'static Mod) + Send + 'static) {
        self.thread("every", move |m| {
            while !m.stopping() {
                f(m);
                let until = Instant::now() + period;
                while !m.stopping() && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(20).min(period));
                }
            }
        });
    }

    /// Serves channel `name` (`tessera send <name> ...`) until the mod is unloaded.
    pub fn serve(&'static self, name: &str, handle: impl Fn(&str) -> String + Send + Sync + 'static) -> Result<(), String> {
        let what = format!("channel {name}");
        let served = channel::serve_until(name, move |line| guard(&what, || handle(line)).unwrap_or_else(|| "the mod panicked: see the log".into()))
            .map_err(|e| format!("channel {name}: {e}"))?;
        self.channels.lock().unwrap_or_else(|e| e.into_inner()).push((name.to_string(), served));
        Ok(())
    }

    /// `f` runs when the mod is unloaded, before its hooks are taken off.
    pub fn on_unload(&self, f: impl FnOnce() + Send + 'static) {
        self.on_unload.lock().unwrap_or_else(|e| e.into_inner()).push(Box::new(f));
    }

    /// Undoes what was made through this struct; the problems, if any.
    fn undo(&self) -> Vec<String> {
        self.stopping.store(true, Ordering::SeqCst);
        let mut problems = Vec::new();
        let callbacks = std::mem::take(&mut *self.on_unload.lock().unwrap_or_else(|e| e.into_inner()));
        for f in callbacks.into_iter().rev() {
            if guard("on_unload", f).is_none() {
                problems.push("on_unload panicked".to_string());
            }
        }
        let mut hooks = std::mem::take(&mut *self.hooks.lock().unwrap_or_else(|e| e.into_inner()));
        // The last made first: a hook may sit on top of an earlier one.
        while let Some(mut h) = hooks.pop() {
            // SAFETY: a hook this mod made.
            if let Err(e) = unsafe { h.remove() } {
                problems.push(format!("hook at {:#x} not taken off: {e}", h.target()));
            }
        }
        for (name, served) in std::mem::take(&mut *self.channels.lock().unwrap_or_else(|e| e.into_inner())) {
            if !served.stop(Duration::from_secs(5)) {
                problems.push(format!("channel {name}: an answer was still running after 5 s"));
            }
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        for (name, t) in std::mem::take(&mut *self.threads.lock().unwrap_or_else(|e| e.into_inner())) {
            while !t.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            if t.is_finished() {
                let _ = t.join();
            } else {
                problems.push(format!("thread {name} still running after 5 s (does it check stopping()?)"));
            }
        }
        problems
    }
}

/// `tessera_mod_init` of a mod made with [`mod_main!`](crate::mod_main).
///
/// # Safety
/// `raw` and `mod_dir` as the host passes them.
pub unsafe fn start(raw: *const TesseraApi, mod_dir: *const std::ffi::c_char, init: fn(&'static Mod) -> Result<(), String>) -> i32 {
    if mod_dir.is_null() {
        return 1;
    }
    let dir = PathBuf::from(std::ffi::CStr::from_ptr(mod_dir).to_string_lossy().into_owned());
    let manifest = Manifest::parse(&std::fs::read_to_string(dir.join("manifest.txt")).unwrap_or_default());
    let mut manifest = manifest;
    if manifest.id.is_empty() {
        manifest.id = dir.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| "mod".into());
    }
    let Some(api) = Api::new(raw, &manifest.id) else { return 1 };
    let m = Mod {
        api,
        dir,
        manifest,
        stopping: AtomicBool::new(false),
        hooks: Mutex::new(Vec::new()),
        threads: Mutex::new(Vec::new()),
        channels: Mutex::new(Vec::new()),
        on_unload: Mutex::new(Vec::new()),
    };
    if THIS.set(m).is_err() {
        return 1; // initialised twice: the host never does
    }
    let Some(m) = THIS.get() else { return 1 };
    // A panic anywhere in the mod: its message and place in the game's log.
    std::panic::set_hook(Box::new(|info| {
        if let Some(m) = this() {
            m.log(format!("panic: {info}"));
        }
    }));
    match catch_unwind(AssertUnwindSafe(|| init(m))) {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            m.log(format!("did not start: {e}"));
            for p in m.undo() {
                m.log(p);
            }
            2
        }
        Err(_) => {
            m.log("did not start: its start function panicked (the line before says where)");
            for p in m.undo() {
                m.log(p);
            }
            3
        }
    }
}

/// `tessera_mod_unload` of a mod made with [`mod_main!`](crate::mod_main): 0 when everything
/// it made is undone (its code can be let go of), 1 when not.
pub fn stop() -> i32 {
    let Some(m) = this() else { return 0 };
    let problems = m.undo();
    for p in &problems {
        m.log(p);
    }
    i32::from(!problems.is_empty())
}

/// Writes the mod's `tessera_mod_init` and `tessera_mod_unload` around a start function
/// `fn(&'static Mod) -> Result<(), String>`. See [`crate::modkit`].
#[macro_export]
macro_rules! mod_main {
    ($start:path) => {
        /// # Safety
        /// Called once by the Tessera host.
        #[no_mangle]
        pub unsafe extern "C" fn tessera_mod_init(api: *const $crate::TesseraApi, mod_dir: *const ::std::ffi::c_char) -> i32 {
            $crate::modkit::start(api, mod_dir, $start)
        }

        /// Called by the host before the mod is replaced in the running game.
        #[no_mangle]
        pub extern "C" fn tessera_mod_unload() -> i32 {
            $crate::modkit::stop()
        }
    };
}
