//! Counter-Strike 2 for mods: the interface of `cs2-lib`, the library of the official `cs2`
//! preset. Put this file in your mod's `src/` (`tessera new --game cs2` does), add
//! `requires = cs2-lib` to its manifest.txt, then:
//!
//! ```ignore
//! mod cs2;
//!
//! fn start(m: &'static Mod) -> Result<(), String> {
//!     let cs = cs2::Cs2::get(m)?;
//!     let schema = cs.create_interface("schemasystem.dll", "SchemaSystem_001");
//!     m.log(format!("SchemaSystem_001 at {schema:?}"));
//!     // The console blocks: from a thread of the mod's own, never the game's.
//!     m.thread("console", move |m| match cs.console("status", 800) {
//!         Ok(out) => m.log(out),
//!         Err(e) => m.log(e),
//!     });
//!     Ok(())
//! }
//! ```
//!
//! The library loads only into a game started with `-insecure` (VAC off, no official
//! servers): in-process code with VAC on would get the account banned. It stays off
//! otherwise, and a mod that requires it is not loaded.
//!
//! What is checked and what is not: every `CreateInterface` the library calls is a function
//! the game's DLLs export (engine2.dll, schemasystem.dll, client.dll, tier0.dll, read from
//! the installed game in December 2026), called as the public Source SDK declares it
//! (`void *CreateInterface(const char *name, int *return_code)`); what the objects it gives
//! are, and their virtual functions, is the mod's own business (not documented by Valve). The
//! console goes through VConsole2 (the game started with `-tools`), as `tessera console` does.

#![allow(dead_code)]

use std::ffi::{c_char, c_void, CString};

/// The name the library registers its table under.
pub const NAME: &str = "cs2.v1";

/// What `cs2-lib` registers under [`NAME`]. Read only the fields within `size`.
#[repr(C)]
pub struct Cs2V1 {
    pub size: u32,
    /// What `CreateInterface` of the loaded module `module` (a DLL file name such as
    /// `"schemasystem.dll"`) gives for `version` (such as `"SchemaSystem_001"`), or null when
    /// the module is not loaded, does not export it, or knows no such version.
    pub create_interface: unsafe extern "C" fn(module: *const c_char, version: *const c_char) -> *mut c_void,
    /// Where the loaded module `name` is, and its size in `size`; 0 when it is not loaded.
    pub module: unsafe extern "C" fn(name: *const c_char, size: *mut usize) -> usize,
    /// Runs a console command through VConsole2 (the game started with `-tools`) and writes
    /// what the console printed in the next `window_ms` into `out` (NUL-terminated, cut to
    /// `cap`). The bytes written, or -1 with the reason in `out`. Blocks: never call it from
    /// one of the game's threads.
    pub console: unsafe extern "C" fn(command: *const c_char, window_ms: u32, out: *mut c_char, cap: usize) -> i64,
}

/// The library, from a mod built with `tessera_sdk::mod_main!`.
#[derive(Clone, Copy)]
pub struct Cs2 {
    t: &'static Cs2V1,
}

impl Cs2 {
    pub fn get(m: &tessera_sdk::modkit::Mod) -> Result<Cs2, String> {
        let p = m
            .api()
            .get_interface(NAME)
            .ok_or("cs2-lib is not loaded: add `requires = cs2-lib` to manifest.txt, install the official cs2 preset, start the game with -insecure")?;
        // SAFETY: registered under NAME by cs2-lib, valid for the process.
        let t = unsafe { &*(p as *const Cs2V1) };
        if (t.size as usize) < std::mem::size_of::<Cs2V1>() {
            return Err("cs2-lib is older than this cs2.rs: update the cs2 preset".into());
        }
        Ok(Cs2 { t })
    }

    /// `CreateInterface` of `module` for `version`; None when there is none.
    pub fn create_interface(&self, module: &str, version: &str) -> Option<*mut c_void> {
        let (m, v) = (CString::new(module).ok()?, CString::new(version).ok()?);
        // SAFETY: NUL-terminated strings, only read.
        let p = unsafe { (self.t.create_interface)(m.as_ptr(), v.as_ptr()) };
        (!p.is_null()).then_some(p)
    }

    /// Where the loaded module `name` is, and its size.
    pub fn module(&self, name: &str) -> Option<(usize, usize)> {
        let n = CString::new(name).ok()?;
        let mut size = 0usize;
        // SAFETY: NUL-terminated; `size` is written.
        let base = unsafe { (self.t.module)(n.as_ptr(), &mut size) };
        (base != 0).then_some((base, size))
    }

    /// A console command and what the console printed in the next `window_ms`. Blocks: from a
    /// thread of the mod's own.
    pub fn console(&self, command: &str, window_ms: u32) -> Result<String, String> {
        let c = CString::new(command).map_err(|_| "a command without NUL bytes".to_string())?;
        let mut out = vec![0u8; 64 * 1024];
        // SAFETY: NUL-terminated command; the buffer's size is given.
        let n = unsafe { (self.t.console)(c.as_ptr(), window_ms, out.as_mut_ptr().cast(), out.len()) };
        let text = String::from_utf8_lossy(&out[..out.iter().position(|&b| b == 0).unwrap_or(0)]).into_owned();
        if n < 0 {
            Err(text)
        } else {
            Ok(text)
        }
    }
}
