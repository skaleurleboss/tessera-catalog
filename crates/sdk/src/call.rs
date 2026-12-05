//! Calling a game library from any language: by the name of a function, with values every
//! language has (nothing, a bool, an integer, a float, a string, a function, a handle).
//!
//! A library publishes, beside its own typed table (`gta5.v1`, ...), a [`CallV1`] table under
//! `call.<library id>` ([`serve`] does it from a Rust function). Whoever runs a mod (the host
//! for a DLL, a script runtime for Lua or WebAssembly) reaches every library through it, so a
//! function a library adds is there in every language at once, with no binding to write.
//!
//! The same layout is in `sdk/tessera.h` (`TesseraValue`, `TesseraCallV1`).
//!
//! - Strings a library returns stay valid until that thread's next call to the same library.
//! - A function passed in ([`Value::Function`]) may be called from any thread the library runs
//!   on (the game's script thread for GTA V's frame) until it is released.
//! - A [`Value::Handle`] stands for something the call started (a frame function, ...): the
//!   runtime of a mod releases every handle the mod still holds when the mod is replaced or
//!   stopped (`release`), so a script never leaves a function behind in the game.

use std::cell::RefCell;
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::OnceLock;

/// The prefix of a library's call table: `call.gta5-lib`.
pub const PREFIX: &str = "call.";

pub const NIL: u32 = 0;
pub const BOOL: u32 = 1;
pub const INT: u32 = 2;
pub const FLOAT: u32 = 3;
pub const STR: u32 = 4;
pub const FUNCTION: u32 = 5;
pub const HANDLE: u32 = 6;

/// The most values a call takes or gives back.
pub const MAX_VALUES: usize = 64;

/// A function passed to a library: `f(user, args, nargs)`, 0 when it ran.
pub type RawFunction = unsafe extern "C" fn(user: *mut c_void, args: *const RawValue, nargs: usize) -> i32;

/// One value, as it crosses between languages. `a`, `b` by `kind`: BOOL, INT, HANDLE: `a`;
/// FLOAT: `a` holds the f64's bits; STR: `a` a pointer to UTF-8 bytes, `b` their length (no NUL
/// needed); FUNCTION: `a` a [`RawFunction`], `b` its user value.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RawValue {
    pub kind: u32,
    pub _pad: u32,
    pub a: u64,
    pub b: u64,
}

/// What a library publishes under `call.<id>`.
#[repr(C)]
pub struct CallV1 {
    pub size: u32,
    /// Its functions, one per line: `name(arguments) -> results : what it does`.
    pub describe: unsafe extern "C" fn() -> *const c_char,
    /// Calls `name` (NUL-terminated). 0: done, `*nout` values written to `out` (at most `cap`).
    /// Otherwise failed, and `out[0]` holds the reason as a string when `cap` > 0.
    pub call: unsafe extern "C" fn(name: *const c_char, args: *const RawValue, nargs: usize, out: *mut RawValue, cap: usize, nout: *mut usize) -> i32,
    /// Ends what the call that gave `handle` started. 1 when it was there.
    pub release: unsafe extern "C" fn(handle: u64) -> i32,
}

/// A function given by the caller, to be called later (from the library's threads).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Function {
    pub f: usize,
    pub user: usize,
}

impl Function {
    /// Calls it with `args`.
    ///
    /// # Safety
    /// Not released by whoever gave it (they say how long it lives).
    pub unsafe fn call(&self, args: &[Value]) -> bool {
        // A string's bytes live on the heap: moving `keep` as it grows leaves them in place.
        let mut keep = Vec::new();
        let raw: Vec<RawValue> = args.iter().map(|v| v.to_raw(&mut keep)).collect();
        let f: RawFunction = std::mem::transmute(self.f);
        f(self.user as *mut c_void, raw.as_ptr(), raw.len()) == 0
    }
}

/// A value, owned.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Function(Function),
    Handle(u64),
}

impl Value {
    /// # Safety
    /// `v` must be as [`RawValue`] says (a string's bytes readable for its length).
    pub unsafe fn from_raw(v: &RawValue) -> Value {
        match v.kind {
            BOOL => Value::Bool(v.a != 0),
            INT => Value::Int(v.a as i64),
            FLOAT => Value::Float(f64::from_bits(v.a)),
            STR if v.a != 0 => Value::Str(String::from_utf8_lossy(std::slice::from_raw_parts(v.a as *const u8, v.b as usize)).into_owned()),
            STR => Value::Str(String::new()),
            FUNCTION => Value::Function(Function { f: v.a as usize, user: v.b as usize }),
            HANDLE => Value::Handle(v.a),
            _ => Value::Nil,
        }
    }

    /// The raw value; a string's bytes are kept in `keep`, which must outlive the raw value.
    pub fn to_raw(&self, keep: &mut Vec<Vec<u8>>) -> RawValue {
        let (kind, a, b) = match self {
            Value::Nil => (NIL, 0, 0),
            Value::Bool(x) => (BOOL, u64::from(*x), 0),
            Value::Int(x) => (INT, *x as u64, 0),
            Value::Float(x) => (FLOAT, x.to_bits(), 0),
            Value::Str(s) => {
                keep.push(s.as_bytes().to_vec());
                let bytes = keep.last().map_or(&[][..], Vec::as_slice);
                (STR, bytes.as_ptr() as u64, bytes.len() as u64)
            }
            Value::Function(f) => (FUNCTION, f.f as u64, f.user as u64),
            Value::Handle(h) => (HANDLE, *h, 0),
        };
        RawValue { kind, _pad: 0, a, b }
    }

    /// What kind of value, in words (for error messages).
    pub fn kind_name(&self) -> &'static str {
        match self {
            Value::Nil => "nothing",
            Value::Bool(_) => "a bool",
            Value::Int(_) => "an integer",
            Value::Float(_) => "a number",
            Value::Str(_) => "a string",
            Value::Function(_) => "a function",
            Value::Handle(_) => "a handle",
        }
    }
}

/// Reading the arguments of a call, with errors that say which one is wrong.
pub struct Args<'a> {
    pub name: &'a str,
    pub values: &'a [Value],
}

impl Args<'_> {
    fn wrong(&self, i: usize, want: &str) -> String {
        match self.values.get(i) {
            None => format!("{}: argument {} ({want}) is missing", self.name, i + 1),
            Some(v) => format!("{}: argument {} should be {want}, not {}", self.name, i + 1, v.kind_name()),
        }
    }
    pub fn len(&self) -> usize {
        self.values.len()
    }
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
    pub fn str(&self, i: usize) -> Result<&str, String> {
        match self.values.get(i) {
            Some(Value::Str(s)) => Ok(s),
            _ => Err(self.wrong(i, "a string")),
        }
    }
    /// An integer (a float with no fraction is taken too: some languages have only floats).
    pub fn int(&self, i: usize) -> Result<i64, String> {
        match self.values.get(i) {
            Some(Value::Int(x)) => Ok(*x),
            Some(Value::Float(x)) if x.fract() == 0.0 => Ok(*x as i64),
            Some(Value::Bool(b)) => Ok(i64::from(*b)),
            _ => Err(self.wrong(i, "an integer")),
        }
    }
    pub fn float(&self, i: usize) -> Result<f64, String> {
        match self.values.get(i) {
            Some(Value::Float(x)) => Ok(*x),
            Some(Value::Int(x)) => Ok(*x as f64),
            _ => Err(self.wrong(i, "a number")),
        }
    }
    pub fn function(&self, i: usize) -> Result<Function, String> {
        match self.values.get(i) {
            Some(Value::Function(f)) => Ok(*f),
            _ => Err(self.wrong(i, "a function")),
        }
    }
    pub fn handle(&self, i: usize) -> Result<u64, String> {
        match self.values.get(i) {
            Some(Value::Handle(h)) => Ok(*h),
            Some(Value::Int(h)) => Ok(*h as u64),
            _ => Err(self.wrong(i, "a handle")),
        }
    }
    /// The integer at `i`, or `default` when there is none.
    pub fn int_or(&self, i: usize, default: i64) -> Result<i64, String> {
        if matches!(self.values.get(i), None | Some(Value::Nil)) {
            Ok(default)
        } else {
            self.int(i)
        }
    }
}

// ---- the library's side ----

/// What a library answers calls with.
pub struct Handlers {
    pub describe: &'static str,
    pub call: fn(&Args) -> Result<Vec<Value>, String>,
    pub release: fn(u64) -> bool,
}

static HANDLERS: OnceLock<(Handlers, CString)> = OnceLock::new();

thread_local! {
    /// The strings of this thread's last answer, alive until its next call.
    static ANSWER: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "C" fn served_describe() -> *const c_char {
    HANDLERS.get().map_or(c"".as_ptr(), |h| h.1.as_ptr())
}

unsafe extern "C" fn served_call(name: *const c_char, args: *const RawValue, nargs: usize, out: *mut RawValue, cap: usize, nout: *mut usize) -> i32 {
    if !nout.is_null() {
        *nout = 0;
    }
    let result = std::panic::catch_unwind(|| {
        let Some((h, _)) = HANDLERS.get() else { return Err("not ready".to_string()) };
        if name.is_null() || nargs > MAX_VALUES || (nargs > 0 && args.is_null()) {
            return Err("bad call".to_string());
        }
        let name = CStr::from_ptr(name).to_string_lossy();
        let raw = if nargs == 0 { &[][..] } else { std::slice::from_raw_parts(args, nargs) };
        let values: Vec<Value> = raw.iter().map(|v| Value::from_raw(v)).collect();
        (h.call)(&Args { name: &name, values: &values })
    })
    .unwrap_or_else(|_| Err("the library panicked (see the log)".to_string()));
    ANSWER.with(|keep| {
        let mut keep = keep.borrow_mut();
        keep.clear();
        let (code, values) = match result {
            Ok(v) => (0, v),
            Err(e) => (1, vec![Value::Str(e)]),
        };
        let n = values.len().min(cap);
        if !out.is_null() {
            for (i, v) in values.iter().take(n).enumerate() {
                *out.add(i) = v.to_raw(&mut keep);
            }
            if !nout.is_null() {
                *nout = n;
            }
        }
        code
    })
}

unsafe extern "C" fn served_release(handle: u64) -> i32 {
    std::panic::catch_unwind(|| HANDLERS.get().is_some_and(|h| (h.0.release)(handle))).map_or(0, i32::from)
}

static SERVED: CallV1 = CallV1 { size: std::mem::size_of::<CallV1>() as u32, describe: served_describe, call: served_call, release: served_release };

/// Publishes the library's calls under `call.<id>` (once per DLL).
pub fn serve(api: &crate::Api, id: &str, handlers: Handlers) -> Result<(), String> {
    let text = CString::new(handlers.describe.replace('\0', " ")).unwrap_or_default();
    HANDLERS.set((handlers, text)).map_err(|_| "the calls are already served".to_string())?;
    // SAFETY: a static of CallV1's layout.
    if unsafe { api.register_interface(&format!("{PREFIX}{id}"), &SERVED as *const CallV1 as *const c_void) } {
        Ok(())
    } else {
        Err(format!("{PREFIX}{id} is already registered"))
    }
}

// ---- the caller's side ----

/// A library's calls, as found in the game.
#[derive(Clone, Copy)]
pub struct Library {
    table: &'static CallV1,
}

impl Library {
    /// The calls of library `id` (`gta5-lib`), if it is loaded and serves them.
    pub fn get(api: &crate::Api, id: &str) -> Option<Library> {
        let p = api.get_interface(&format!("{PREFIX}{id}"))?;
        // SAFETY: registered under call.<id>, which promises CallV1, alive for the process.
        let table = unsafe { &*(p as *const CallV1) };
        (table.size as usize >= std::mem::size_of::<CallV1>()).then_some(Library { table })
    }

    /// # Safety
    /// `p` must point at a [`CallV1`] valid for the process.
    pub unsafe fn from_raw(p: *const c_void) -> Library {
        Library { table: &*(p as *const CallV1) }
    }

    pub fn describe(&self) -> String {
        // SAFETY: the library returns a NUL-terminated string it keeps.
        unsafe { CStr::from_ptr((self.table.describe)()) }.to_string_lossy().into_owned()
    }

    /// Calls `name` with `args`.
    pub fn call(&self, name: &str, args: &[Value]) -> Result<Vec<Value>, String> {
        let name_c = CString::new(name).map_err(|_| "a function name has no NUL".to_string())?;
        let mut keep = Vec::new();
        let raw: Vec<RawValue> = args.iter().map(|v| v.to_raw(&mut keep)).collect();
        let mut out = [RawValue::default(); MAX_VALUES];
        let mut n = 0usize;
        // SAFETY: buffers of the sizes given, alive through the call.
        let code = unsafe { (self.table.call)(name_c.as_ptr(), raw.as_ptr(), raw.len(), out.as_mut_ptr(), out.len(), &mut n) };
        // SAFETY: the library wrote n values, its strings alive until this thread's next call.
        let values: Vec<Value> = out[..n.min(MAX_VALUES)].iter().map(|v| unsafe { Value::from_raw(v) }).collect();
        if code == 0 {
            Ok(values)
        } else {
            Err(match values.first() {
                Some(Value::Str(s)) => s.clone(),
                _ => format!("{name} failed ({code})"),
            })
        }
    }

    pub fn release(&self, handle: u64) -> bool {
        // SAFETY: a plain value.
        unsafe { (self.table.release)(handle) == 1 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(a: &Args) -> Result<Vec<Value>, String> {
        match a.name {
            "add" => Ok(vec![Value::Int(a.int(0)? + a.int(1)?)]),
            "greet" => Ok(vec![Value::Str(format!("hello {}", a.str(0)?)), Value::Float(0.5)]),
            "twice" => {
                let f = a.function(0)?;
                // SAFETY: the test's function, alive.
                unsafe {
                    f.call(&[Value::Int(1)]);
                    f.call(&[Value::Int(2)]);
                }
                Ok(vec![Value::Handle(7)])
            }
            other => Err(format!("no function {other}")),
        }
    }

    static SEEN: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    unsafe extern "C" fn seen(user: *mut c_void, args: *const RawValue, n: usize) -> i32 {
        let v = Value::from_raw(&*args);
        assert_eq!(n, 1);
        if let Value::Int(x) = v {
            SEEN.fetch_add(x * user as i64, std::sync::atomic::Ordering::SeqCst);
        }
        0
    }

    #[test]
    fn values_cross_and_come_back() {
        let _ = HANDLERS.set((Handlers { describe: "add(int, int) -> int", call: answer, release: |h| h == 7 }, CString::new("add(int, int) -> int").unwrap()));
        // SAFETY: the static table.
        let lib = unsafe { Library::from_raw(&SERVED as *const CallV1 as *const c_void) };
        assert_eq!(lib.describe(), "add(int, int) -> int");
        assert_eq!(lib.call("add", &[Value::Int(2), Value::Float(3.0)]), Ok(vec![Value::Int(5)]));
        assert_eq!(lib.call("greet", &[Value::Str("bob".into())]), Ok(vec![Value::Str("hello bob".into()), Value::Float(0.5)]));
        assert_eq!(lib.call("add", &[Value::Int(2)]), Err("add: argument 2 (an integer) is missing".into()));
        assert_eq!(lib.call("greet", &[Value::Int(2)]), Err("greet: argument 1 should be a string, not an integer".into()));
        assert_eq!(lib.call("nope", &[]), Err("no function nope".into()));
        let f = Value::Function(Function { f: seen as *const () as usize, user: 10 });
        assert_eq!(lib.call("twice", &[f]), Ok(vec![Value::Handle(7)]));
        assert_eq!(SEEN.load(std::sync::atomic::Ordering::SeqCst), 30);
        assert!(lib.release(7));
        assert!(!lib.release(8));
    }
}
