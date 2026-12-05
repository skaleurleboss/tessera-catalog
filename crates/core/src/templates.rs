//! Projects to start from that both `tessera new` and the app's Atelier write: a game
//! library (a DLL that gives other mods functions, in every language, by name).

/// A library's manifest.
pub fn library_manifest(id: &str, games: &str, lib: &str) -> String {
    format!(
        "# A Tessera library: it gives other mods functions, called by name from any language\n\
# (Lua, WebAssembly, Rust, C). Loaded before the mods, only when one has `requires = {id}`.\n\
id = {id}\nname = {id}\nversion = 0.1.0\nkind = backend\n\
# The games it is for: profile ids separated by commas, or * for any game.\n\
games = {games}\nentry = {lib}.dll\n"
    )
}

/// What a new library offers, one function per line (the library serves this same text, and
/// `tessera libs` shows it without the game).
pub fn library_describe() -> String {
    "hello(name) -> string : a greeting\n\
add(a, b) -> integer : the sum of two integers\n\
every(ms, function) -> handle : calls the function with 1, 2, 3... every ms milliseconds, until the handle is released (or the mod that gave it stops)\n"
        .to_string()
}

/// A new library's code.
pub fn library_lib_rs(id: &str) -> String {
    format!(
        r#"//! {id}, a Tessera library: functions for other mods, by name, from any language.
//!
//! Each function is a line of mod/describe.txt (what `describe` and `tessera libs` show) and
//! a branch of `answer` below. A mod uses it with `requires = {id}` in its manifest, then:
//!   Lua:          local lib = tessera.lib("{id}")  print(lib.hello("you"))
//!   WebAssembly:  Lib("{id}").call("hello", &[Value::str("you")])
//!   Rust (DLL):   tessera_sdk::call::Library::get(m.api(), "{id}")
//!   C (DLL):      api->get_interface("call.{id}")   (TesseraCallV1, tessera.h)
//!
//! Try it: `tessera dev --factice` in this folder, then a mod that requires it
//! (`tessera new try-{id} --lua`, add `requires = {id}` to its manifest.txt).

use std::sync::atomic::{{AtomicU64, Ordering}};
use std::sync::Mutex;
use std::time::Duration;

use tessera_sdk::call::{{Args, Handlers, Value}};
use tessera_sdk::modkit::Mod;

/// What the library does, by function name. An Err is the caller's error (an exception in Lua,
/// an Err in Rust, a message in C).
fn answer(a: &Args) -> Result<Vec<Value>, String> {{
    Ok(match a.name {{
        "hello" => vec![Value::Str(format!("hello {{}}", a.str(0)?))],
        "add" => vec![Value::Int(a.int(0)? + a.int(1)?)],
        "every" => {{
            // A function given by the caller, called from a thread of ours, until released.
            let (ms, f) = (a.int(0)?.max(1) as u64, a.function(1)?);
            let handle = NEXT.fetch_add(1, Ordering::SeqCst);
            RUNNING.lock().unwrap_or_else(|e| e.into_inner()).push(handle);
            std::thread::spawn(move || {{
                let mut n = 0;
                while RUNNING.lock().unwrap_or_else(|e| e.into_inner()).contains(&handle) {{
                    n += 1;
                    // SAFETY: called until its handle is released, as callers expect.
                    unsafe {{ f.call(&[Value::Int(n)]) }};
                    std::thread::sleep(Duration::from_millis(ms));
                }}
            }});
            vec![Value::Handle(handle)]
        }}
        other => return Err(format!("{id} has no function {{other}} (see describe)")),
    }})
}}

static NEXT: AtomicU64 = AtomicU64::new(1);
static RUNNING: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// Ends what a call that gave `handle` started (the runtimes call it when a mod stops).
fn release(handle: u64) -> bool {{
    let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    let n = running.len();
    running.retain(|h| *h != handle);
    running.len() != n
}}

fn start(m: &'static Mod) -> Result<(), String> {{
    tessera_sdk::call::serve(m.api(), m.id(), Handlers {{ describe: include_str!("../mod/describe.txt"), call: answer, release }})?;
    m.log(format!("{{}} {{}}: its functions are served to every mod", m.id(), m.manifest().version));
    Ok(())
}}

tessera_sdk::mod_main!(start);
"#
    )
}

/// A Lua mod that uses library `lib`, to try it.
pub fn lua_trying(id: &str, lib: &str) -> String {
    format!(
        "-- {id}: tries {lib}.\nlocal lib = tessera.lib(\"{lib}\")\ntessera.log(lib.describe())\ntessera.log(lib.hello(tessera.id))\ntessera.log(\"2 + 3 = \" .. lib.add(2, 3))\nlib.every(1000, function(n) tessera.log(\"every: \" .. n) end)\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_is_a_backend_that_describes_its_functions() {
        let m = tessera_sdk::Manifest::parse(&library_manifest("my-lib", "*", "my_lib"));
        assert!(m.is_backend());
        assert_eq!((m.id.as_str(), m.entry.as_str()), ("my-lib", "my_lib.dll"));
        assert_eq!(m.refusal("anything", None, tessera_sdk::ABI_MINOR), None);
        let code = library_lib_rs("my-lib");
        for f in library_describe().lines().map(|l| l.split('(').next().unwrap()) {
            assert!(code.contains(&format!("\"{f}\" =>")), "{f} is described but not answered");
        }
        assert!(code.contains("include_str!(\"../mod/describe.txt\")"));
    }
}
