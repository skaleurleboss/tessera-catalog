//! `tessera libs [<id>]`: the libraries mods can use (the games' libraries from official
//! presets, the runtimes that come with Tessera, your own in the mods folder) and what each
//! offers, read from its `describe.txt`: no game needed.

use std::path::Path;

use tessera_core::libraries::{all, Found};
use tessera_core::paths::{libraries_dir, mods_dir};

fn describe(f: &Found) -> Option<String> {
    f.describe()
}

pub fn command(args: &[String]) -> Result<(), String> {
    // The runtimes built beside this program, in place (as tessera run / dev puts them).
    if let Some(from) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
        tessera_core::runtimes::install(from, &libraries_dir());
    }
    let found = all(&libraries_dir(), &mods_dir());
    let Some(id) = args.first() else {
        if found.is_empty() {
            println!("No library installed. A game's official preset brings its own (Catalogue in the app,");
            println!("or tessera preset import); the Lua and WebAssembly runtimes come with the first");
            println!("tessera run / launch / dev. Make one: tessera new <id> --library");
            return Ok(());
        }
        for f in &found {
            let m = &f.manifest;
            let what = match f.from {
                "runtime" => format!("runtime for .{} mods", tessera_sdk::runtime::RUNTIMES.iter().find(|r| r.1 == m.id).map_or("?", |r| r.0)),
                "yours" => format!("yours (mods folder), for {}", m.games),
                _ => format!("from the official preset, for {}", m.games),
            };
            let n = describe(f).map(|d| d.lines().filter(|l| !l.trim().is_empty()).count());
            let functions = match (f.from, n) {
                ("runtime", _) => String::new(),
                (_, Some(n)) => format!(" · {n} function(s)"),
                (_, None) => " · no describe.txt".into(),
            };
            println!("{:<12} {:<8} {what}{functions}", m.id, m.version);
        }
        println!("\ntessera libs <id>: what one offers, and how to call it from each language.");
        return Ok(());
    };
    let f = found.iter().find(|f| f.manifest.id.eq_ignore_ascii_case(id)).ok_or_else(|| {
        format!("no library {id} installed (tessera libs lists them: {})", found.iter().map(|f| f.manifest.id.as_str()).collect::<Vec<_>>().join(", "))
    })?;
    let m = &f.manifest;
    println!("{} {} ({}), {}", m.id, m.version, f.from, f.dir.display());
    if !m.builds.is_empty() {
        println!("game builds: {}", m.builds.join(", "));
    }
    println!();
    match describe(f) {
        Some(d) => print!("{d}"),
        None => println!("(no describe.txt: ask it in the game, with describe)"),
    }
    if f.from != "runtime" {
        let id = &m.id;
        println!(
            "\nIn a mod: `requires = {id}` in its manifest.txt, then
  Lua           local lib = tessera.lib(\"{id}\")   lib.<function>(...)
  WebAssembly   Lib(\"{id}\").call(\"<function>\", &[...])            (src/tessera.rs)
  Rust (DLL)    tessera_sdk::call::Library::get(m.api(), \"{id}\")   (an Option), then .call(\"<function>\", &[...])
  C (DLL)       TesseraCallV1 *lib = api->get_interface(\"call.{id}\");   lib->call(\"<function>\", ...)
tessera doc langages: values, functions, handles, errors."
        );
    }
    Ok(())
}
