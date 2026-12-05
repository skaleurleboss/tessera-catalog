//! lua-lib: Tessera's Lua runtime. A mod whose entry is a `.lua` file is run here, in a Lua
//! 5.4 state of its own, with:
//!
//! ```lua
//! tessera.id, tessera.game, tessera.game_version     -- this mod, the game
//! tessera.log("hello", 42)                           -- a line in the log (print does the same)
//! tessera.setting("speed")                           -- setting.speed of manifest.txt, typed
//! tessera.every(1000, function() ... end)            -- every second (return false to stop)
//! tessera.after(500, function() ... end)             -- once
//! tessera.serve(function(line) return "got " .. line end)   -- tessera send <id> ...
//! tessera.on_unload(function() ... end)
//! local gta5 = tessera.lib("gta5-lib")               -- any game library, by its id
//! gta5.on_frame(function() local me = gta5.native("PLAYER_PED_ID") end)
//! print(gta5.describe())                             -- what the library offers
//! ```
//!
//! A library's functions are reached by name through its `call.<id>` table
//! (`tessera_sdk::call`): what a library offers is here without a line of binding.

use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use mlua::{Lua, MultiValue, RegistryKey, Value as LuaValue, Variadic};
use tessera_sdk::call::{Function, Library, RawValue, Value};
use tessera_sdk::modkit::Mod;
use tessera_sdk::runtime::{RuntimeV1, Script};
use tessera_sdk::settings::Kind;

/// A running Lua mod: its script's record and its state. Never freed (see [`Script`]).
struct Running {
    script: &'static Script,
    lua: Lua,
}

/// A Lua function given to a library.
struct Callback {
    run: &'static Running,
    key: RegistryKey,
    failed: AtomicBool,
}

/// Called by a library (on any of its threads) for a Lua function it was given.
unsafe extern "C" fn callback(user: *mut c_void, args: *const RawValue, nargs: usize) -> i32 {
    let cb = &*(user as *const Callback);
    if !cb.run.script.alive() || cb.failed.load(Ordering::SeqCst) {
        return 1;
    }
    let raw = if nargs == 0 || args.is_null() { &[][..] } else { std::slice::from_raw_parts(args, nargs) };
    let values: Vec<Value> = raw.iter().map(|v| Value::from_raw(v)).collect();
    let run = cb.run;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> mlua::Result<()> {
        let f: mlua::Function = run.lua.registry_value(&cb.key)?;
        let args: MultiValue = values.into_iter().map(|v| to_lua(&run.lua, v)).collect::<mlua::Result<_>>()?;
        f.call::<()>(args)
    }));
    match result {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            cb.failed.store(true, Ordering::SeqCst);
            run.script.log(format!("a function given to a library failed, it runs no more: {e}"));
            1
        }
        Err(_) => {
            cb.failed.store(true, Ordering::SeqCst);
            run.script.log("a function given to a library panicked, it runs no more");
            1
        }
    }
}

fn to_value(run: &'static Running, v: LuaValue) -> mlua::Result<Value> {
    Ok(match v {
        LuaValue::Nil => Value::Nil,
        LuaValue::Boolean(b) => Value::Bool(b),
        LuaValue::Integer(i) => Value::Int(i),
        LuaValue::Number(n) => Value::Float(n),
        LuaValue::String(s) => Value::Str(s.to_string_lossy()),
        LuaValue::Function(f) => {
            let key = run.lua.create_registry_value(f)?;
            let cb: &'static Callback = Box::leak(Box::new(Callback { run, key, failed: AtomicBool::new(false) }));
            Value::Function(Function { f: callback as *const () as usize, user: cb as *const Callback as usize })
        }
        other => return Err(mlua::Error::runtime(format!("a library takes nil, booleans, numbers, strings and functions, not a {}", other.type_name()))),
    })
}

fn to_lua(lua: &Lua, v: Value) -> mlua::Result<LuaValue> {
    Ok(match v {
        Value::Nil | Value::Function(_) => LuaValue::Nil,
        Value::Bool(b) => LuaValue::Boolean(b),
        Value::Int(i) => LuaValue::Integer(i),
        Value::Handle(h) => LuaValue::Integer(h as i64),
        Value::Float(f) => LuaValue::Number(f),
        Value::Str(s) => LuaValue::String(lua.create_string(&s)?),
    })
}

/// Logs a Lua error and says the function runs no more (for timers and channels).
fn failed(script: &Script, what: &str, e: &mlua::Error) {
    script.log(format!("{what} failed, it runs no more: {e}"));
}

/// The table a library is reached by: `lib.name(...)` (or `lib:name(...)`) calls `name`.
fn library_table(run: &'static Running, id: &str) -> mlua::Result<mlua::Table> {
    let lib: Library = run.script.library(id).map_err(mlua::Error::runtime)?;
    let lua = &run.lua;
    let t = lua.create_table()?;
    let describe = lib.describe();
    t.set("describe", lua.create_function(move |_, _: Variadic<LuaValue>| Ok(describe.clone()))?)?;
    let meta = lua.create_table()?;
    let lib_id = id.to_string();
    meta.set(
        "__index",
        lua.create_function(move |lua, (this, name): (mlua::Table, String)| {
            let call_name = name.clone();
            let id = lib_id.clone();
            let this_for_call = this.clone();
            let f = lua.create_function(move |lua, args: Variadic<LuaValue>| {
                // `lib:name(...)` passes the table first: not an argument.
                let mut args: Vec<LuaValue> = args.into_iter().collect();
                if matches!(args.first(), Some(LuaValue::Table(t)) if *t == this_for_call) {
                    args.remove(0);
                }
                let values = args.into_iter().map(|v| to_value(run, v)).collect::<mlua::Result<Vec<_>>>()?;
                let out = run.script.call(&lib, &call_name, &values).map_err(|e| mlua::Error::runtime(format!("{id}.{call_name}: {e}")))?;
                out.into_iter().map(|v| to_lua(lua, v)).collect::<mlua::Result<MultiValue>>()
            })?;
            // Found once, kept: the next call does not come back here.
            this.raw_set(name, f.clone())?;
            Ok(f)
        })?,
    )?;
    t.set_metatable(Some(meta))?;
    Ok(t)
}

/// A setting, typed as its manifest line declares it.
fn setting(run: &'static Running, name: &str) -> mlua::Result<LuaValue> {
    let settings = run.script.settings();
    let Some(text) = settings.get(name) else { return Ok(LuaValue::Nil) };
    let kind = run.script.manifest.settings.iter().find(|s| s.name == name).map(|s| &s.kind);
    Ok(match kind {
        Some(Kind::Bool) => LuaValue::Boolean(settings.bool(name)),
        Some(Kind::Int { .. }) => settings.int(name).map_or(LuaValue::Nil, LuaValue::Integer),
        Some(Kind::Float { .. }) => settings.float(name).map_or(LuaValue::Nil, LuaValue::Number),
        _ => LuaValue::String(run.lua.create_string(text)?),
    })
}

/// The `tessera` table.
fn install(run: &'static Running) -> mlua::Result<()> {
    let lua = &run.lua;
    let s = run.script;
    let t = lua.create_table()?;
    t.set("id", s.id.as_str())?;
    t.set("game", s.api().game_id())?;
    t.set("game_version", s.api().game_version())?;
    let line = |args: Variadic<LuaValue>| args.iter().map(|v| v.to_string().unwrap_or_else(|_| format!("<{}>", v.type_name()))).collect::<Vec<_>>().join(" ");
    t.set("log", lua.create_function(move |_, args: Variadic<LuaValue>| {
        s.log(line(args));
        Ok(())
    })?)?;
    lua.globals().set("print", lua.create_function(move |_, args: Variadic<LuaValue>| {
        s.log(line(args));
        Ok(())
    })?)?;
    t.set("setting", lua.create_function(move |_, name: String| setting(run, &name))?)?;
    t.set("lib", lua.create_function(move |_, id: String| library_table(run, &id))?)?;
    let timer = move |ms: u64, f: mlua::Function, once: bool| -> mlua::Result<()> {
        let key = run.lua.create_registry_value(f)?;
        s.every(Duration::from_millis(ms), move || {
            let r = run.lua.registry_value::<mlua::Function>(&key).and_then(|f| f.call::<LuaValue>(()));
            match r {
                Ok(LuaValue::Boolean(false)) => false,
                Ok(_) => !once,
                Err(e) => {
                    failed(s, if once { "tessera.after" } else { "tessera.every" }, &e);
                    false
                }
            }
        });
        Ok(())
    };
    t.set("every", lua.create_function(move |_, (ms, f): (u64, mlua::Function)| timer(ms, f, false))?)?;
    t.set("after", lua.create_function(move |_, (ms, f): (u64, mlua::Function)| timer(ms, f, true))?)?;
    t.set(
        "serve",
        lua.create_function(move |lua, f: mlua::Function| {
            let key = lua.create_registry_value(f)?;
            s.serve(move |line| match run.lua.registry_value::<mlua::Function>(&key).and_then(|f| f.call::<LuaValue>(line.to_string())) {
                Ok(v) => v.to_string().unwrap_or_default(),
                Err(e) => format!("error: {e}"),
            })
            .map_err(mlua::Error::runtime)
        })?,
    )?;
    t.set(
        "on_unload",
        lua.create_function(move |lua, f: mlua::Function| {
            let key = lua.create_registry_value(f)?;
            s.on_unload(move || {
                if let Err(e) = run.lua.registry_value::<mlua::Function>(&key).and_then(|f| f.call::<()>(())) {
                    s.log(format!("on_unload: {e}"));
                }
            });
            Ok(())
        })?,
    )?;
    lua.globals().set("tessera", t)?;
    // A script must not end the game's process.
    if let Ok(os) = lua.globals().get::<mlua::Table>("os") {
        os.set("exit", LuaValue::Nil)?;
    }
    Ok(())
}

/// Starts the Lua mod in `dir`.
fn start_script(raw: *const tessera_sdk::TesseraApi, dir: *const c_char) -> Result<(), String> {
    // SAFETY: as the host passes them.
    let script = unsafe { Script::new(raw, dir) }?;
    let run: &'static Running = Box::leak(Box::new(Running { script, lua: Lua::new() }));
    let started = (|| {
        let code = tessera_sdk::runtime::read_entry(&script.entry())?;
        install(run).map_err(|e| e.to_string())?;
        run.lua.load(&code[..]).set_name(format!("@{}", script.manifest.entry)).exec().map_err(|e| e.to_string())
    })();
    if let Err(e) = started {
        script.log(&e);
        script.stop();
        return Err(e);
    }
    Ok(())
}

unsafe extern "C" fn load(api: *const tessera_sdk::TesseraApi, dir: *const c_char) -> i32 {
    match std::panic::catch_unwind(|| start_script(api, dir)) {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            if let Some(m) = tessera_sdk::modkit::this() {
                m.log(format!("a script did not start: {e}"));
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
    if !unsafe { tessera_sdk::runtime::register(m.api(), "lua", &RUNTIME) } {
        return Err("runtime.lua is already registered: another Lua runtime?".into());
    }
    m.log("Lua 5.4: .lua mods are run here");
    Ok(())
}

tessera_sdk::mod_main!(start);
