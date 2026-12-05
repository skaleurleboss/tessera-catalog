//! Tessera for a mod compiled to WebAssembly from Rust (`cargo build --release --target
//! wasm32-unknown-unknown`; `tessera dev` does it). Nothing else to depend on.
//!
//! ```ignore
//! mod tessera;
//! use tessera::{log, Lib, Value};
//!
//! #[no_mangle]
//! pub extern "C" fn tessera_start() -> i32 {
//!     log("hello");
//!     let gta5 = Lib("gta5-lib");
//!     // A function is given by the name of an export: `frame` below.
//!     let _ = gta5.call("on_frame", &[Value::function("frame")]);
//!     0
//! }
//!
//! #[no_mangle]
//! pub extern "C" fn frame(args: *mut u8, len: usize) {
//!     let _args = tessera::args(args, len);
//!     if let Ok(me) = Lib("gta5-lib").call("native", &[Value::str("PLAYER_PED_ID")]) { ... }
//! }
//! ```
//!
//! Any game library is reached the same way, by its id and a function's name: what it offers
//! is in `Lib(id).describe()`, or on the catalog's page.

#![allow(dead_code)]

#[link(wasm_import_module = "tessera")]
extern "C" {
    #[link_name = "log"]
    fn t_log(ptr: *const u8, len: usize);
    #[link_name = "setting"]
    fn t_setting(name: *const u8, name_len: usize, out: *mut u8, cap: usize) -> i32;
    #[link_name = "call"]
    fn t_call(lib: *const u8, lib_len: usize, name: *const u8, name_len: usize, args: *const u8, args_len: usize, out: *mut u8, cap: usize) -> i32;
    #[link_name = "every"]
    fn t_every(ms: u32, export: *const u8, export_len: usize);
    #[link_name = "serve"]
    fn t_serve(export: *const u8, export_len: usize);
    #[link_name = "reply"]
    fn t_reply(ptr: *const u8, len: usize);
}

/// A value going to a library or coming from one.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    /// A function, by the name of one of this module's exports `(args: *mut u8, len: usize)`.
    Function(String),
    /// Stands for something a call started (a frame function...): give it back to stop it.
    Handle(u64),
}

impl Value {
    pub fn str(s: &str) -> Value {
        Value::Str(s.to_string())
    }
    pub fn function(export: &str) -> Value {
        Value::Function(export.to_string())
    }
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            Value::Handle(h) => Some(*h as i64),
            Value::Bool(b) => Some(i64::from(*b)),
            _ => None,
        }
    }
    pub fn as_float(&self) -> Option<f64> {
        match self {
            Value::Float(f) => Some(*f),
            Value::Int(i) => Some(*i as f64),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
}

fn put_text(out: &mut Vec<u8>, tag: u8, s: &str) {
    out.push(tag);
    out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

/// Values, encoded as the runtime reads them.
pub fn encode(values: &[Value]) -> Vec<u8> {
    let mut out = Vec::new();
    for v in values {
        match v {
            Value::Nil => out.push(0),
            Value::Bool(b) => out.extend_from_slice(&[1, u8::from(*b)]),
            Value::Int(i) => {
                out.push(2);
                out.extend_from_slice(&i.to_le_bytes());
            }
            Value::Float(f) => {
                out.push(3);
                out.extend_from_slice(&f.to_le_bytes());
            }
            Value::Str(s) => put_text(&mut out, 4, s),
            Value::Function(e) => put_text(&mut out, 5, e),
            Value::Handle(h) => {
                out.push(6);
                out.extend_from_slice(&h.to_le_bytes());
            }
        }
    }
    out
}

/// Encoded values, read.
pub fn decode(mut b: &[u8]) -> Vec<Value> {
    fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        if b.len() < n {
            return None;
        }
        let (h, r) = b.split_at(n);
        *b = r;
        Some(h)
    }
    fn word(b: &mut &[u8]) -> Option<[u8; 8]> {
        let mut w = [0u8; 8];
        w.copy_from_slice(take(b, 8)?);
        Some(w)
    }
    fn text(b: &mut &[u8]) -> Option<String> {
        let n = take(b, 4)?;
        let n = u32::from_le_bytes([n[0], n[1], n[2], n[3]]) as usize;
        Some(String::from_utf8_lossy(take(b, n)?).into_owned())
    }
    let mut out = Vec::new();
    while let Some(tag) = take(&mut b, 1) {
        let v = match tag[0] {
            0 => Some(Value::Nil),
            1 => take(&mut b, 1).map(|x| Value::Bool(x[0] != 0)),
            2 => word(&mut b).map(|w| Value::Int(i64::from_le_bytes(w))),
            3 => word(&mut b).map(|w| Value::Float(f64::from_le_bytes(w))),
            4 => text(&mut b).map(Value::Str),
            5 => text(&mut b).map(Value::Function),
            6 => word(&mut b).map(|w| Value::Handle(u64::from_le_bytes(w))),
            _ => None,
        };
        match v {
            Some(v) => out.push(v),
            None => break,
        }
    }
    out
}

/// A line in the host's log.
pub fn log(text: &str) {
    // SAFETY: a valid slice of this module's memory.
    unsafe { t_log(text.as_ptr(), text.len()) }
}

/// A setting of manifest.txt (`setting.<name>`), as the player set it.
pub fn setting(name: &str) -> Option<String> {
    let mut buf = vec![0u8; 256];
    loop {
        // SAFETY: valid slices of this module's memory.
        let n = unsafe { t_setting(name.as_ptr(), name.len(), buf.as_mut_ptr(), buf.len()) };
        if n < 0 {
            return None;
        }
        if n as usize <= buf.len() {
            buf.truncate(n as usize);
            return Some(String::from_utf8_lossy(&buf).into_owned());
        }
        buf = vec![0u8; n as usize];
    }
}

/// A game library, by its id (`Lib("gta5-lib")`). The mod's manifest needs `requires = <id>`.
#[derive(Clone, Copy, Debug)]
pub struct Lib(pub &'static str);

impl Lib {
    /// Calls its function `name`.
    pub fn call(&self, name: &str, args: &[Value]) -> Result<Vec<Value>, String> {
        let args = encode(args);
        let mut buf = vec![0u8; 1024];
        loop {
            // SAFETY: valid slices of this module's memory.
            let n = unsafe { t_call(self.0.as_ptr(), self.0.len(), name.as_ptr(), name.len(), args.as_ptr(), args.len(), buf.as_mut_ptr(), buf.len()) };
            if n < 0 {
                let n = (-n as usize).min(buf.len());
                return Err(String::from_utf8_lossy(&buf[..n]).into_owned());
            }
            if n as usize <= buf.len() {
                return Ok(decode(&buf[..n as usize]));
            }
            // More results than room: once more, with room for them. (A call that started
            // something, like on_frame, gives a handle and fits in the first buffer.)
            buf = vec![0u8; n as usize];
        }
    }

    /// What it offers, one function per line, if it has `describe`.
    pub fn describe(&self) -> String {
        self.call("describe", &[]).ok().and_then(|v| v.first().and_then(|x| x.as_str().map(str::to_string))).unwrap_or_default()
    }
}

/// Calls the export `export` (`(args, len)`) every `ms` milliseconds.
pub fn every(ms: u32, export: &str) {
    // SAFETY: a valid slice of this module's memory.
    unsafe { t_every(ms, export.as_ptr(), export.len()) }
}

/// `tessera send <id> <line>` calls the export `export` (`(args, len)`, the line as a string);
/// it answers with [`reply`].
pub fn serve(export: &str) {
    // SAFETY: a valid slice of this module's memory.
    unsafe { t_serve(export.as_ptr(), export.len()) }
}

/// The channel's answer, from inside the serve export.
pub fn reply(text: &str) {
    // SAFETY: a valid slice of this module's memory.
    unsafe { t_reply(text.as_ptr(), text.len()) }
}

/// The values an export received (and the memory they were in given back).
pub fn args(ptr: *mut u8, len: usize) -> Vec<Value> {
    if ptr.is_null() || len == 0 {
        return Vec::new();
    }
    // SAFETY: allocated by tessera_alloc below, for exactly `len` bytes, given to us once.
    let bytes = unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(ptr, len)) };
    decode(&bytes)
}

/// Room for values the runtime passes to an export (freed by [`args`]).
#[no_mangle]
pub extern "C" fn tessera_alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()) as *mut u8
}
