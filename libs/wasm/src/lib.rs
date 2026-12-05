//! wasm-lib: Tessera's WebAssembly runtime. A mod whose entry is a `.wasm` module is run here,
//! so a mod can be written in any language that compiles to WebAssembly (Rust, C, C++, Zig,
//! Go, AssemblyScript...). The module is interpreted (wasmi): it sees only what is below, and
//! a call that runs too long is stopped instead of freezing the game.
//!
//! What the module imports, from `"tessera"` (pointers and lengths into its memory, exported as
//! `memory`; texts are UTF-8):
//!
//! | import | |
//! |---|---|
//! | `log(ptr, len)` | a line in the log |
//! | `setting(name, name_len, out, cap) -> i32` | a setting's text: its length (written up to `cap`), -1 when there is none |
//! | `call(lib, lib_len, name, name_len, args, args_len, out, cap) -> i32` | calls a function of a game library (`tessera_sdk::call`): ≥ 0, the results' encoded length (written up to `cap`; call again with more room if larger); < 0, failed, `-n` the length of the reason written to `out` |
//! | `every(ms, export, export_len)` | calls the export every `ms` |
//! | `serve(export, export_len)` | `tessera send <id> line` calls the export with the line; it answers with `reply(ptr, len)` |
//! | `reply(ptr, len)` | the channel's answer (inside the serve export) |
//!
//! What it exports: `memory`; `tessera_start` (`() -> i32`, 0 = started; or `() -> ()`);
//! optionally `tessera_stop` (`() -> ()`), and `tessera_alloc` (`(len) -> ptr`) when it takes
//! functions or a channel that receive values.
//!
//! Values are encoded one after the other, each a tag byte then: 0 nil; 1 bool (1 byte);
//! 2 integer (i64); 3 float (f64); 4 string (u32 length, bytes); 5 function (u32 length, the
//! name of an export `(args, args_len) -> ()` that receives encoded values); 6 handle (u64).
//! Little-endian. Functions, timers and the channel call exports with `(ptr, len)` of encoded
//! values (0, 0 when none).

use std::cell::Cell;
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use tessera_sdk::call::{Function, RawValue, Value};
use tessera_sdk::modkit::Mod;
use tessera_sdk::runtime::{RuntimeV1, Script};
use wasmi::{Caller, Config, Engine, Extern, Instance, Linker, Module, Store};

/// Instructions a call into the module may run before it is stopped (a few seconds).
const FUEL: u64 = 2_000_000_000;
const NIL: u8 = 0;
const BOOL: u8 = 1;
const INT: u8 = 2;
const FLOAT: u8 = 3;
const STR: u8 = 4;
const FUNCTION: u8 = 5;
const HANDLE: u8 = 6;

/// The values, encoded; a function as the export it stands for (`export_of`), else nil.
pub fn encode(values: &[Value], export_of: impl Fn(&Function) -> Option<String>) -> Vec<u8> {
    let mut out = Vec::new();
    let text = |out: &mut Vec<u8>, tag: u8, s: &str| {
        out.push(tag);
        out.extend_from_slice(&(s.len() as u32).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    };
    for v in values {
        match v {
            Value::Nil => out.push(NIL),
            Value::Bool(b) => out.extend_from_slice(&[BOOL, u8::from(*b)]),
            Value::Int(i) => {
                out.push(INT);
                out.extend_from_slice(&i.to_le_bytes());
            }
            Value::Float(f) => {
                out.push(FLOAT);
                out.extend_from_slice(&f.to_le_bytes());
            }
            Value::Str(s) => text(&mut out, STR, s),
            Value::Function(f) => match export_of(f) {
                Some(name) => text(&mut out, FUNCTION, &name),
                None => out.push(NIL),
            },
            Value::Handle(h) => {
                out.push(HANDLE);
                out.extend_from_slice(&h.to_le_bytes());
            }
        }
    }
    out
}

fn take<'a>(b: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
    if b.len() < n {
        return Err("the values end too early".into());
    }
    let (head, rest) = b.split_at(n);
    *b = rest;
    Ok(head)
}

fn word(b: &mut &[u8]) -> Result<[u8; 8], String> {
    let w = take(b, 8)?;
    let mut out = [0u8; 8];
    out.copy_from_slice(w);
    Ok(out)
}

fn text(b: &mut &[u8]) -> Result<String, String> {
    let n = take(b, 4)?;
    let n = u32::from_le_bytes([n[0], n[1], n[2], n[3]]) as usize;
    String::from_utf8(take(b, n)?.to_vec()).map_err(|_| "a string is not UTF-8".to_string())
}

/// Encoded values, read; a function comes as the name of an export, made a value by `function`.
pub fn decode(mut b: &[u8], function: impl Fn(&str) -> Value) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    while !b.is_empty() {
        let tag = take(&mut b, 1)?[0];
        out.push(match tag {
            NIL => Value::Nil,
            BOOL => Value::Bool(take(&mut b, 1)?[0] != 0),
            INT => Value::Int(i64::from_le_bytes(word(&mut b)?)),
            FLOAT => Value::Float(f64::from_le_bytes(word(&mut b)?)),
            STR => Value::Str(text(&mut b)?),
            FUNCTION => function(&text(&mut b)?),
            HANDLE => Value::Handle(u64::from_le_bytes(word(&mut b)?)),
            t => return Err(format!("unknown value tag {t}")),
        });
    }
    Ok(out)
}

/// What the module's imports reach.
struct Host {
    run: &'static Running,
    /// The channel's answer, set by `reply`.
    reply: Option<String>,
}

/// A running WebAssembly mod. Never freed (see [`Script`]).
struct Running {
    script: &'static Script,
    store: Mutex<Option<Store<Host>>>,
    instance: OnceLock<Instance>,
}

/// An export given to a library as a function.
struct Callback {
    run: &'static Running,
    export: String,
    failed: AtomicBool,
}

thread_local! {
    /// This thread is inside a module (a library calling back at once cannot enter it again).
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

fn function_value(run: &'static Running, export: &str) -> Value {
    let cb: &'static Callback = Box::leak(Box::new(Callback { run, export: export.to_string(), failed: AtomicBool::new(false) }));
    Value::Function(Function { f: callback as *const () as usize, user: cb as *const Callback as usize })
}

/// The export a function value stands for, when it is one of this runtime's.
fn export_of(f: &Function) -> Option<String> {
    // SAFETY: only this runtime's callbacks carry `callback`, with a Callback as user value.
    (f.f == callback as *const () as usize).then(|| unsafe { &*(f.user as *const Callback) }.export.clone())
}

fn memory(caller: &Caller<'_, Host>) -> Result<wasmi::Memory, wasmi::Error> {
    caller.get_export("memory").and_then(Extern::into_memory).ok_or_else(|| wasmi::Error::new("the module exports no memory"))
}

fn read(caller: &Caller<'_, Host>, ptr: i32, len: i32) -> Result<Vec<u8>, wasmi::Error> {
    let mem = memory(caller)?;
    let data = mem.data(caller);
    let (p, n) = (ptr as u32 as usize, len as u32 as usize);
    data.get(p..p.saturating_add(n)).map(<[u8]>::to_vec).ok_or_else(|| wasmi::Error::new("a pointer outside the module's memory"))
}

fn read_text(caller: &Caller<'_, Host>, ptr: i32, len: i32) -> Result<String, wasmi::Error> {
    Ok(String::from_utf8_lossy(&read(caller, ptr, len)?).into_owned())
}

/// Writes `bytes` at `ptr` (up to `cap`).
fn write(caller: &mut Caller<'_, Host>, ptr: i32, cap: i32, bytes: &[u8]) -> Result<(), wasmi::Error> {
    let mem = memory(caller)?;
    let n = bytes.len().min(cap.max(0) as usize);
    let p = ptr as u32 as usize;
    let data = mem.data_mut(caller);
    let dest = data.get_mut(p..p.saturating_add(n)).ok_or_else(|| wasmi::Error::new("a pointer outside the module's memory"))?;
    dest.copy_from_slice(&bytes[..n]);
    Ok(())
}

/// Calls export `name` with encoded `args` (copied into the module through `tessera_alloc`).
fn call_export(store: &mut Store<Host>, instance: &Instance, name: &str, args: &[u8]) -> Result<(), String> {
    store.set_fuel(FUEL).map_err(|e| e.to_string())?;
    let (ptr, len) = if args.is_empty() {
        (0, 0)
    } else {
        let alloc = instance.get_typed_func::<i32, i32>(&*store, "tessera_alloc").map_err(|_| "the module exports no tessera_alloc(len) -> ptr to receive values".to_string())?;
        let ptr = alloc.call(&mut *store, args.len() as i32).map_err(|e| e.to_string())?;
        let mem = instance.get_memory(&*store, "memory").ok_or("the module exports no memory")?;
        mem.write(&mut *store, ptr as u32 as usize, args).map_err(|e| e.to_string())?;
        (ptr, args.len() as i32)
    };
    let f = instance.get_typed_func::<(i32, i32), ()>(&*store, name).map_err(|_| format!("no export {name}(ptr, len)"))?;
    f.call(&mut *store, (ptr, len)).map_err(|e| e.to_string())
}

/// Runs `f` with the module's store, unless this thread is already inside the module.
fn with_store<R>(run: &'static Running, f: impl FnOnce(&mut Store<Host>, &Instance) -> Result<R, String>) -> Result<R, String> {
    if INSIDE.with(Cell::get) {
        return Err("a library called back into the module while the module was calling it".into());
    }
    let mut guard = run.store.lock().unwrap_or_else(|e| e.into_inner());
    let (Some(store), Some(instance)) = (guard.as_mut(), run.instance.get()) else { return Err("the module is not running".into()) };
    INSIDE.with(|c| c.set(true));
    let r = f(store, instance);
    INSIDE.with(|c| c.set(false));
    r
}

/// Called by a library (on any of its threads) for an export it was given.
unsafe extern "C" fn callback(user: *mut c_void, args: *const RawValue, nargs: usize) -> i32 {
    let cb = &*(user as *const Callback);
    if !cb.run.script.alive() || cb.failed.load(Ordering::SeqCst) {
        return 1;
    }
    let raw = if nargs == 0 || args.is_null() { &[][..] } else { std::slice::from_raw_parts(args, nargs) };
    let values: Vec<Value> = raw.iter().map(|v| Value::from_raw(v)).collect();
    let encoded = encode(&values, export_of);
    let run = cb.run;
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| with_store(run, |store, inst| call_export(store, inst, &cb.export, &encoded))));
    match r {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            cb.failed.store(true, Ordering::SeqCst);
            run.script.log(format!("{} (given to a library) failed, it runs no more: {e}", cb.export));
            1
        }
        Err(_) => {
            cb.failed.store(true, Ordering::SeqCst);
            1
        }
    }
}

fn linker(engine: &Engine) -> Result<Linker<Host>, String> {
    let mut l = Linker::<Host>::new(engine);
    l.func_wrap("tessera", "log", |caller: Caller<'_, Host>, ptr: i32, len: i32| -> Result<(), wasmi::Error> {
        let text = read_text(&caller, ptr, len)?;
        caller.data().run.script.log(text);
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    l.func_wrap("tessera", "setting", |mut caller: Caller<'_, Host>, name: i32, name_len: i32, out: i32, cap: i32| -> Result<i32, wasmi::Error> {
        let name = read_text(&caller, name, name_len)?;
        let settings = caller.data().run.script.settings();
        let Some(v) = settings.get(&name).map(str::to_string) else { return Ok(-1) };
        write(&mut caller, out, cap, v.as_bytes())?;
        Ok(v.len() as i32)
    })
    .map_err(|e| e.to_string())?;
    l.func_wrap(
        "tessera",
        "call",
        |mut caller: Caller<'_, Host>, lib: i32, lib_len: i32, name: i32, name_len: i32, args: i32, args_len: i32, out: i32, cap: i32| -> Result<i32, wasmi::Error> {
            let run = caller.data().run;
            let lib_id = read_text(&caller, lib, lib_len)?;
            let name = read_text(&caller, name, name_len)?;
            let args = read(&caller, args, args_len)?;
            let result = decode(&args, |export| function_value(run, export))
                .and_then(|values| run.script.library(&lib_id).and_then(|l| run.script.call(&l, &name, &values)))
                .map_err(|e| format!("{lib_id}.{name}: {e}"));
            match result {
                Ok(values) => {
                    let bytes = encode(&values, export_of);
                    write(&mut caller, out, cap, &bytes)?;
                    Ok(bytes.len() as i32)
                }
                Err(e) => {
                    write(&mut caller, out, cap, e.as_bytes())?;
                    Ok(-(e.len().max(1) as i32))
                }
            }
        },
    )
    .map_err(|e| e.to_string())?;
    l.func_wrap("tessera", "every", |caller: Caller<'_, Host>, ms: i32, export: i32, export_len: i32| -> Result<(), wasmi::Error> {
        let run = caller.data().run;
        let export = read_text(&caller, export, export_len)?;
        run.script.every(Duration::from_millis(ms.max(1) as u64), move || match with_store(run, |store, inst| call_export(store, inst, &export, &[])) {
            Ok(()) => true,
            Err(e) => {
                run.script.log(format!("{export} (every {ms} ms) failed, it runs no more: {e}"));
                false
            }
        });
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    l.func_wrap("tessera", "serve", |caller: Caller<'_, Host>, export: i32, export_len: i32| -> Result<(), wasmi::Error> {
        let run = caller.data().run;
        let export = read_text(&caller, export, export_len)?;
        run.script
            .serve(move |line| {
                let args = encode(&[Value::Str(line.to_string())], export_of);
                with_store(run, |store, inst| {
                    store.data_mut().reply = None;
                    call_export(store, inst, &export, &args)?;
                    Ok(store.data_mut().reply.take().unwrap_or_default())
                })
                .unwrap_or_else(|e| format!("error: {e}"))
            })
            .map_err(wasmi::Error::new)
    })
    .map_err(|e| e.to_string())?;
    l.func_wrap("tessera", "reply", |mut caller: Caller<'_, Host>, ptr: i32, len: i32| -> Result<(), wasmi::Error> {
        let text = read_text(&caller, ptr, len)?;
        caller.data_mut().reply = Some(text);
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    Ok(l)
}

/// Starts the module's `tessera_start`.
fn call_start(store: &mut Store<Host>, inst: &Instance) -> Result<(), String> {
    store.set_fuel(FUEL).map_err(|e| e.to_string())?;
    if let Ok(f) = inst.get_typed_func::<(), i32>(&*store, "tessera_start") {
        match f.call(&mut *store, ()).map_err(|e| e.to_string())? {
            0 => Ok(()),
            code => Err(format!("tessera_start returned {code}")),
        }
    } else if let Ok(f) = inst.get_typed_func::<(), ()>(&*store, "tessera_start") {
        f.call(&mut *store, ()).map_err(|e| e.to_string())
    } else {
        Err("the module exports no tessera_start".into())
    }
}

/// Starts the WebAssembly mod in `dir`.
fn start_module(raw: *const tessera_sdk::TesseraApi, dir: *const c_char) -> Result<(), String> {
    // SAFETY: as the host passes them.
    let script = unsafe { Script::new(raw, dir) }?;
    let run: &'static Running = Box::leak(Box::new(Running { script, store: Mutex::new(None), instance: OnceLock::new() }));
    let started = (|| -> Result<(), String> {
        let bytes = tessera_sdk::runtime::read_entry(&script.entry())?;
        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module = Module::new(&engine, &bytes).map_err(|e| format!("{}: {e}", script.manifest.entry))?;
        let mut store = Store::new(&engine, Host { run, reply: None });
        store.set_fuel(FUEL).map_err(|e| e.to_string())?;
        let instance = linker(&engine)?.instantiate_and_start(&mut store, &module).map_err(|e| format!("{}: {e}", script.manifest.entry))?;
        let _ = run.instance.set(instance);
        *run.store.lock().unwrap_or_else(|e| e.into_inner()) = Some(store);
        with_store(run, call_start)?;
        script.on_unload(move || {
            let _ = with_store(run, |store, inst| match inst.get_typed_func::<(), ()>(&*store, "tessera_stop") {
                Ok(f) => {
                    store.set_fuel(FUEL).map_err(|e| e.to_string())?;
                    f.call(&mut *store, ()).map_err(|e| e.to_string())
                }
                Err(_) => Ok(()),
            });
        });
        Ok(())
    })();
    if let Err(e) = started {
        script.log(&e);
        script.stop();
        return Err(e);
    }
    Ok(())
}

unsafe extern "C" fn load(api: *const tessera_sdk::TesseraApi, dir: *const c_char) -> i32 {
    match std::panic::catch_unwind(|| start_module(api, dir)) {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            if let Some(m) = tessera_sdk::modkit::this() {
                m.log(format!("a module did not start: {e}"));
            }
            1
        }
        Err(_) => 2,
    }
}

unsafe extern "C" fn unload(id: *const c_char) -> i32 {
    tessera_sdk::runtime::unload(id)
}

static RUNTIME: RuntimeV1 = RuntimeV1 { size: std::mem::size_of::<RuntimeV1>() as u32, load, unload };

fn start(m: &'static Mod) -> Result<(), String> {
    // SAFETY: a static.
    if !unsafe { tessera_sdk::runtime::register(m.api(), "wasm", &RUNTIME) } {
        return Err("runtime.wasm is already registered: another WebAssembly runtime?".into());
    }
    m.log("WebAssembly: .wasm mods are run here");
    Ok(())
}

tessera_sdk::mod_main!(start);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_round_trip() {
        let v = vec![Value::Nil, Value::Bool(true), Value::Int(-5), Value::Float(1.25), Value::Str("hé".into()), Value::Handle(9)];
        let b = encode(&v, |_| None);
        assert_eq!(decode(&b, |_| Value::Nil), Ok(v));
        assert!(decode(&[STR, 9, 0, 0, 0, b'a'], |_| Value::Nil).is_err());
        assert!(decode(&[42], |_| Value::Nil).is_err());
        // A function travels as the name of an export.
        let b = [FUNCTION, 4, 0, 0, 0, b't', b'i', b'c', b'k'];
        assert_eq!(decode(&b, |name| Value::Str(format!("export {name}"))), Ok(vec![Value::Str("export tick".into())]));
    }
}
