//! GTA V Enhanced for mods: the interface of `gta5-lib`, the library of the official
//! `gta5-enhanced` preset. Put this file in your mod's `src/` (`tessera new --game
//! gta5-enhanced` does), add `requires = gta5-lib` to its manifest.txt, then:
//!
//! ```ignore
//! mod gta5;
//!
//! fn start(m: &'static Mod) -> Result<(), String> {
//!     let gta = gta5::Gta5::get(m)?;
//!     gta.on_frame(m, |f| {
//!         // Each frame, on the game's script thread: natives can be called here only.
//!         let me = f.call("PLAYER_PED_ID", &[])?[0];
//!         let _ = f.call("SET_ENTITY_HEALTH", &[me, 200, 0, 0])?;
//!         Ok(())
//!     })
//! }
//! ```
//!
//! Natives are called by the names of `names-1158.16.txt` (in the library's folder), with
//! 64-bit arguments: integers and handles as they are, `gta5::float(x)`, `gta5::bool(b)`,
//! a text as `CString::as_ptr() as u64` (kept alive through the call). A native returns up
//! to three words (a Vector3 takes three: `gta5::vector(&ret)`).
//!
//! The library runs on GTA V Enhanced 1.0.1158.16 only, story mode: the build its native
//! table is for. On another build it stays off, and a mod that requires it is not loaded.

#![allow(dead_code)]

use std::ffi::{c_char, c_void, CStr, CString};

/// The name the library registers its table under.
pub const NAME: &str = "gta5.v1";

/// Called once per game frame with the `user` it was added with.
pub type FrameFn = unsafe extern "C" fn(user: *mut c_void);

/// What `gta5-lib` registers under [`NAME`]. `size` is the library's `size_of::<Gta5V1>()`:
/// fields may be appended later; read only those within it.
#[repr(C)]
pub struct Gta5V1 {
    pub size: u32,
    /// The build the library runs on (`"1.0.1158.16"`).
    pub build: unsafe extern "C" fn() -> *const c_char,
    /// Adds `f(user)`, called once per game frame on the game's script thread. 1 when added.
    pub on_frame: unsafe extern "C" fn(f: FrameFn, user: *mut c_void) -> i32,
    /// Removes it; 1 when it was there. When it returns, `f` is not running and will not run
    /// again (called from inside `f` itself, it only takes it off).
    pub off_frame: unsafe extern "C" fn(f: FrameFn, user: *mut c_void) -> i32,
    /// The handler of the native `name`, 0 when the table has none of that name.
    pub handler: unsafe extern "C" fn(name: *const c_char) -> usize,
    /// Calls `handler` with `nargs` (at most 32) 64-bit arguments and writes its three return
    /// words to `ret`. Only inside an on_frame function: else -1 and nothing is called.
    pub call: unsafe extern "C" fn(handler: usize, args: *const u64, nargs: usize, ret: *mut u64) -> i32,
    /// The game's hash of a name (Jenkins one-at-a-time over the lower-cased name).
    pub joaat: unsafe extern "C" fn(name: *const c_char) -> u32,
}

/// The game's hash of a name (Jenkins one-at-a-time over the lower-cased name), as models
/// and many natives take it.
pub fn joaat(name: &str) -> u32 {
    let mut h: u32 = 0;
    for b in name.bytes().map(|b| b.to_ascii_lowercase()) {
        h = h.wrapping_add(u32::from(b));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// A float argument.
pub fn float(x: f32) -> u64 {
    u64::from(x.to_bits())
}

/// A BOOL argument.
pub fn bool(b: bool) -> u64 {
    u64::from(b)
}

/// A float return word.
pub fn as_float(w: u64) -> f32 {
    f32::from_bits(w as u32)
}

/// A Vector3 return (x, y, z).
pub fn vector(ret: &[u64; 3]) -> (f32, f32, f32) {
    (as_float(ret[0]), as_float(ret[1]), as_float(ret[2]))
}

/// The library, from a mod built with `tessera_sdk::mod_main!`.
#[derive(Clone, Copy)]
pub struct Gta5 {
    t: &'static Gta5V1,
}

impl Gta5 {
    pub fn get(m: &tessera_sdk::modkit::Mod) -> Result<Gta5, String> {
        let p = m
            .api()
            .get_interface(NAME)
            .ok_or("gta5-lib is not loaded: add `requires = gta5-lib` to manifest.txt, and install the official gta5-enhanced preset")?;
        // SAFETY: registered under NAME by gta5-lib, valid for the process.
        let t = unsafe { &*(p as *const Gta5V1) };
        if (t.size as usize) < std::mem::size_of::<Gta5V1>() {
            return Err("gta5-lib is older than this gta5.rs: update the gta5-enhanced preset".into());
        }
        Ok(Gta5 { t })
    }

    pub fn build(&self) -> String {
        // SAFETY: a NUL-terminated string kept by the library.
        unsafe { CStr::from_ptr((self.t.build)()) }.to_string_lossy().into_owned()
    }

    pub fn handler(&self, name: &str) -> Option<usize> {
        let c = CString::new(name).ok()?;
        // SAFETY: NUL-terminated, only read.
        let h = unsafe { (self.t.handler)(c.as_ptr()) };
        (h != 0).then_some(h)
    }

    /// Runs `f` once per game frame on the script thread, until the mod is unloaded (then it
    /// is taken off before the mod's code goes). An error it returns is logged once.
    pub fn on_frame(&self, m: &'static tessera_sdk::modkit::Mod, f: impl FnMut(&Frame) -> Result<(), String> + Send + 'static) -> Result<(), String> {
        struct State {
            f: Box<dyn FnMut(&Frame) -> Result<(), String> + Send>,
            frame: Frame,
            m: &'static tessera_sdk::modkit::Mod,
            failed: bool,
        }
        unsafe extern "C" fn tramp(user: *mut c_void) {
            // SAFETY: the State this function was added with, alive until off_frame.
            let s = &mut *(user as *mut State);
            if s.failed {
                return;
            }
            let frame = s.frame;
            match tessera_sdk::modkit::guard("on_frame", || (s.f)(&frame)) {
                Some(Ok(())) => {}
                Some(Err(e)) => {
                    s.m.log(format!("on_frame: {e} (it runs no more)"));
                    s.failed = true;
                }
                None => s.failed = true,
            }
        }
        let state = Box::into_raw(Box::new(State { f: Box::new(f), frame: Frame { t: self.t }, m, failed: false }));
        // SAFETY: tramp and a State that lives until it is taken off.
        if unsafe { (self.t.on_frame)(tramp, state as *mut c_void) } != 1 {
            // SAFETY: not added: still ours alone.
            drop(unsafe { Box::from_raw(state) });
            return Err("gta5-lib did not take the frame function".into());
        }
        let (t, user) = (self.t, state as usize);
        m.on_unload(move || {
            // SAFETY: taken off first; once off_frame returns, nothing runs it.
            unsafe {
                (t.off_frame)(tramp, user as *mut c_void);
                drop(Box::from_raw(user as *mut State));
            }
        });
        Ok(())
    }
}

/// What an on_frame function can do: call natives.
#[derive(Clone, Copy)]
pub struct Frame {
    t: &'static Gta5V1,
}

impl Frame {
    /// Calls the native `name` with `args`; its three return words.
    pub fn call(&self, name: &str, args: &[u64]) -> Result<[u64; 3], String> {
        let c = CString::new(name).map_err(|_| format!("{name:?}: not a name"))?;
        // SAFETY: NUL-terminated, only read.
        let h = unsafe { (self.t.handler)(c.as_ptr()) };
        if h == 0 {
            return Err(format!("{name}: no native of that name in this build"));
        }
        self.call_at(h, args).map_err(|e| format!("{name}: {e}"))
    }

    /// Calls a handler found with [`Gta5::handler`] (faster: no lookup by name).
    pub fn call_at(&self, handler: usize, args: &[u64]) -> Result<[u64; 3], String> {
        if args.len() > 32 {
            return Err("more than 32 arguments".into());
        }
        let mut ret = [0u64; 3];
        // SAFETY: the library checks it runs on the frame; the buffers are sized.
        match unsafe { (self.t.call)(handler, args.as_ptr(), args.len(), ret.as_mut_ptr()) } {
            0 => Ok(ret),
            _ => Err("natives are called from an on_frame function only".into()),
        }
    }

    pub fn joaat(&self, name: &str) -> u32 {
        joaat(name)
    }
}
