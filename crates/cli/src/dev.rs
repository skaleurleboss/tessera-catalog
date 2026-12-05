//! Making mods: `tessera new` (a project to start from), `tessera dev` (build, install, and
//! replace the mod in the running game at each change, the host's log shown live) and
//! `tessera log` (the host's log, `-f` to follow it).

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

use tessera_core::paths::{host_log, mods_dir};
use tessera_sdk::Manifest;

use crate::flag;

const NEW_USAGE: &str = "usage: tessera new <id> [--game <profile>] [--lua | --wasm | --c | --library] [--uses <library>] [--in <folder>]";
const DEV_USAGE: &str = "usage: tessera dev [<project folder>] [--factice] [--game <profile>] [--for <seconds>]";

fn usable_id(id: &str) -> bool {
    (2..=40).contains(&id.len()) && id.starts_with(|c: char| c.is_ascii_lowercase()) && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The manifest of a new project.
fn manifest(id: &str, games: &str, entry: &str) -> String {
    format!(
        "# A Tessera mod: this folder, its entry beside this file (tessera dev puts it there).\n\
id = {id}\nname = {id}\nversion = 0.1.0\n\
# The games it is for: profile ids separated by commas, or * for any game.\n\
games = {games}\nentry = {entry}\n\
# A setting: the app shows it as a field, its value is kept in settings.txt.\n\
setting.greeting = text hello : What the mod says when it starts\n"
    )
}

fn rust_lib(id: &str) -> String {
    format!(
        r#"//! {id}, a Tessera mod.
//!
//! Try it: `tessera dev` in this folder builds it, installs it, and replaces it in the game
//! (started through Tessera) at each change you save; `tessera dev --factice` tries it in a
//! stand-in game instead. What the mod logs is shown as it happens.

use tessera_sdk::modkit::Mod;

fn start(m: &'static Mod) -> Result<(), String> {{
    m.log(format!("{{}} {{}} started in {{}}", m.id(), m.manifest().version, m.api().game_id()));

    // A setting of manifest.txt, as the app saved it.
    let greeting = m.settings().get("greeting").unwrap_or("hello").to_string();
    m.log(&greeting);

    // A line channel into the running mod: `tessera send {id} ping`.
    m.serve("{id}", |line| format!("{id} got: {{line}}"))?;

    // More, all undone when the mod is replaced (see tessera_sdk::modkit):
    //   m.every(Duration::from_secs(1), |m| ...)            a loop on a thread of its own
    //   m.hook_import("kernel32.dll", "Sleep", detour as *const () as usize)   hooks
    //   m.hook_inline(address, detour as *const () as usize)
    //   m.signature("name")                                  an address from signatures/
    Ok(())
}}

tessera_sdk::mod_main!(start);
"#
    )
}

fn rust_cargo(id: &str, lib: &str) -> String {
    format!(
        "[package]\nname = \"{id}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\nname = \"{lib}\"\ncrate-type = [\"cdylib\"]\n\n[dependencies]\n\
# The SDK of the Tessera that made this project, refreshed by `tessera dev`.\n\
tessera-sdk = {{ path = \".tessera-sdk\" }}\n{}\n\n# A project of its own, whatever folder it is in.\n[workspace]\n",
        tessera_core::sdk::WINDOWS_SYS
    )
}

fn c_source(id: &str) -> String {
    format!(
        r#"/* {id}, a Tessera mod in C. Build it with build.cmd, or `tessera dev` in this folder. */
#include <stdio.h>
#include "tessera.h"

TESSERA_MOD_INIT
{{
    char line[512];
    snprintf(line, sizeof line, "started in %s (folder %s)", api->game_id, mod_dir);
    api->log("{id}", line);
    return 0;
}}

/* Lets `tessera dev` replace the mod in the running game: undo here what the mod did
   (hooks, threads), then return 0. */
TESSERA_MOD_UNLOAD
{{
    return 0;
}}
"#
    )
}

fn c_build(lib: &str) -> String {
    format!(
        "@echo off\r\nrem Builds mod\\{lib}.dll with Microsoft's C compiler (Visual Studio Build Tools).\r\nsetlocal\r\ncd /d \"%~dp0\"\r\n\
where cl >nul 2>nul && goto build\r\n\
set \"VSWHERE=%ProgramFiles(x86)%\\Microsoft Visual Studio\\Installer\\vswhere.exe\"\r\n\
if not exist \"%VSWHERE%\" goto nocc\r\n\
for /f \"usebackq delims=\" %%i in (`\"%VSWHERE%\" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set \"VS=%%i\"\r\n\
if not defined VS goto nocc\r\n\
call \"%VS%\\VC\\Auxiliary\\Build\\vcvars64.bat\" >nul\r\n\
:build\r\nif not exist build mkdir build\r\n\
cl /nologo /LD /O2 /W3 /Fobuild\\ src\\mod.c /Fe:mod\\{lib}.dll /link /NOLOGO /IMPLIB:build\\{lib}.lib\r\nexit /b %errorlevel%\r\n\
:nocc\r\necho No C compiler found: install Visual Studio Build Tools, with \"Desktop development with C++\".\r\nexit /b 1\r\n"
    )
}

/// A Lua mod's script. `lib`: the game's library, used by name.
fn lua_main(id: &str, lib: Option<&str>) -> String {
    let mut s = format!(
        r#"-- {id}, a Tessera mod in Lua. `tessera dev` in this folder installs it and replaces it in the
-- running game at each save (`tessera dev --factice`: in a stand-in game).
--
-- tessera.log(...)  tessera.setting(name)  tessera.every(ms, f)  tessera.after(ms, f)
-- tessera.serve(f)  tessera.on_unload(f)  tessera.lib(id): a game library, by name

tessera.log(tessera.id .. " started in " .. tessera.game)
tessera.log(tessera.setting("greeting") or "hello")

-- A line channel into the running mod: `tessera send {id} ping`.
tessera.serve(function(line) return "{id} got: " .. line end)
"#
    );
    match lib {
        Some("gta5-lib") => s.push_str(
            r#"
-- GTA V's library (requires = gta5-lib in manifest.txt). print(gta5.describe()) lists it all.
local gta5 = tessera.lib("gta5-lib")
gta5.on_frame(function()
    -- Each frame, on the game's script thread: natives are called here.
    -- local me = gta5.native("PLAYER_PED_ID")
    -- local x, y, z = gta5.native_vector("GET_ENTITY_COORDS", me, true)
end)
"#,
        ),
        Some(l) => s.push_str(&format!("\n-- The game's library (requires = {l} in manifest.txt): what it offers.\nlocal lib = tessera.lib(\"{l}\")\ntessera.log(lib.describe())\n")),
        None => {}
    }
    s
}

fn wasm_cargo(id: &str, lib: &str) -> String {
    format!(
        "[package]\nname = \"{id}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
# Built for WebAssembly: tessera dev runs `cargo build --release --target wasm32-unknown-unknown`.\n\
[lib]\nname = \"{lib}\"\ncrate-type = [\"cdylib\"]\n\n[profile.release]\nopt-level = \"s\"\n\n\
# A project of its own, whatever folder it is in.\n[workspace]\n"
    )
}

fn wasm_lib_rs(id: &str, lib: Option<&str>) -> String {
    let use_lib = match lib {
        Some("gta5-lib") => {
            "\n    // GTA V's library: `frame` below runs once per frame, where natives are called.\n    if let Err(e) = Lib(\"gta5-lib\").call(\"on_frame\", &[Value::function(\"frame\")]) {\n        log(&e);\n    }\n"
                .to_string()
        }
        Some(l) => format!("\n    // The game's library, by name: what it offers.\n    log(&Lib(\"{l}\").describe());\n"),
        None => String::new(),
    };
    let frame = if lib == Some("gta5-lib") {
        "\n/// Once per game frame (given to gta5-lib's on_frame by name).\n#[no_mangle]\npub extern \"C\" fn frame(args: *mut u8, len: usize) {\n    let _ = tessera::args(args, len);\n    // let me = Lib(\"gta5-lib\").call(\"native\", &[Value::str(\"PLAYER_PED_ID\")]);\n}\n"
    } else {
        ""
    };
    format!(
        r#"//! {id}, a Tessera mod compiled to WebAssembly (any language that does can make one; this
//! one is Rust). `tessera dev` in this folder builds it, installs it, and replaces it in the
//! running game at each save. src/tessera.rs: what the mod can call.

mod tessera;

#[allow(unused_imports)]
use tessera::{{log, setting, Lib, Value}};

#[no_mangle]
pub extern "C" fn tessera_start() -> i32 {{
    log("{id} started");
    log(&setting("greeting").unwrap_or_else(|| "hello".into()));
    // A line channel into the running mod: `tessera send {id} ping`.
    tessera::serve("on_line");
{use_lib}    0
}}

/// A line sent with `tessera send`.
#[no_mangle]
pub extern "C" fn on_line(args: *mut u8, len: usize) {{
    let line = tessera::args(args, len).first().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    tessera::reply(&format!("{id} got: {{line}}"));
}}
{frame}"#
    )
}

/// An installed game library: its id, its folder.
struct GameLibrary {
    id: String,
    dir: PathBuf,
}

/// The library installed for `game` (from its official preset), if any.
fn library_for(libraries: &Path, game: &str) -> Option<GameLibrary> {
    let mut found: Vec<GameLibrary> = fs::read_dir(libraries)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let m = Manifest::parse(&fs::read_to_string(e.path().join("manifest.txt")).ok()?);
            let games = tessera_sdk::list(&m.games);
            games.iter().any(|g| g.eq_ignore_ascii_case(game)).then(|| GameLibrary { id: m.id, dir: e.path() })
        })
        .collect();
    found.sort_by(|a, b| a.id.cmp(&b.id));
    found.into_iter().next()
}

/// The files of the library's `dev` folder with extension `ext` (the mods' side of it).
fn dev_files(lib: &GameLibrary, ext: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(lib.dir.join("dev")).map(|r| r.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == ext)).collect()).unwrap_or_default();
    v.sort();
    v
}

fn rust_lib_with(id: &str, lib: &str, module: &str) -> String {
    format!(
        r#"//! {id}, a Tessera mod that uses {lib}, the game's library (src/{module}.rs: what it offers,
//! with an example at its top).
//!
//! Try it: `tessera dev` in this folder builds it, installs it, and replaces it in the game
//! (started through Tessera) at each change you save.

mod {module};

use tessera_sdk::modkit::Mod;

fn start(m: &'static Mod) -> Result<(), String> {{
    m.log(format!("{{}} {{}} started in {{}}", m.id(), m.manifest().version, m.api().game_id()));
    // {lib} is loaded before this mod (manifest.txt: requires = {lib}); see src/{module}.rs.
    Ok(())
}}

tessera_sdk::mod_main!(start);
"#
    )
}

/// `tessera new <id>`: a project folder to start a mod from.
pub fn new(args: &[String]) -> Result<(), String> {
    let id = args.first().filter(|a| !a.starts_with("--")).ok_or(NEW_USAGE)?;
    if !usable_id(id) {
        return Err(format!("{id}: an id is 2 to 40 lowercase letters, digits and dashes, starting with a letter"));
    }
    let games = flag(args, "--game").unwrap_or("*");
    let parent = PathBuf::from(flag(args, "--in").unwrap_or("."));
    let dir = parent.join(id);
    if dir.exists() {
        return Err(format!("{} already exists", dir.display()));
    }
    let lib = id.replace('-', "_");
    let entry = format!("{lib}.dll");
    let c = args.iter().any(|a| a == "--c");
    // The game's library, when its official preset brought one: the mods' side goes in src/.
    let game_lib = (games != "*").then(|| library_for(&tessera_core::paths::libraries_dir(), games)).flatten();
    if args.iter().any(|a| a == "--library") {
        use tessera_core::templates;
        write(&dir.join("mod").join("manifest.txt"), &templates::library_manifest(id, games, &lib))?;
        write(&dir.join("mod").join("describe.txt"), &templates::library_describe())?;
        write(&dir.join("Cargo.toml"), &rust_cargo(id, &lib))?;
        write(&dir.join("src").join("lib.rs"), &templates::library_lib_rs(id))?;
        write(&dir.join(".gitignore"), "target/\nmod/*.dll\n")?;
        tessera_core::sdk::write(&dir.join(".tessera-sdk"))?;
        println!("tessera: new library {id} in {}", dir.display());
        println!("  its functions: mod\\describe.txt (what mods see) and src\\lib.rs (what they do)");
        println!("  cd {}", dir.display());
        println!("  tessera dev --factice     # builds it and starts it in a stand-in game");
        println!("  then, in another terminal, a mod that uses it:");
        println!("    tessera new try-{id} --lua --uses {id}");
        println!("    cd try-{id}  &&  tessera dev");
        println!("  tessera doc librairie     # how libraries work");
        return Ok(());
    }
    let uses = flag(args, "--uses");
    if args.iter().any(|a| a == "--lua" || a == "--wasm") {
        // Scripts and WebAssembly reach a library by name: nothing of it to copy.
        let lua = args.iter().any(|a| a == "--lua");
        // --uses <library>: any library (yours too), else the game's.
        let lib_id = uses.or(game_lib.as_ref().map(|l| l.id.as_str()));
        let requires = lib_id.map(|l| format!("# A library this mod uses: loaded before it.\nrequires = {l}\n")).unwrap_or_default();
        if lua {
            // One folder: the manifest and the script, nothing to build.
            write(&dir.join("manifest.txt"), &format!("{}{requires}", manifest(id, games, "main.lua")))?;
            let script = match uses {
                Some(l) => tessera_core::templates::lua_trying(id, l),
                None => lua_main(id, lib_id),
            };
            write(&dir.join("main.lua"), &script)?;
        } else {
            write(&dir.join("mod").join("manifest.txt"), &format!("{}{requires}", manifest(id, games, &format!("{lib}.wasm"))))?;
            write(&dir.join("Cargo.toml"), &wasm_cargo(id, &lib))?;
            write(&dir.join("src").join("lib.rs"), &wasm_lib_rs(id, lib_id))?;
            write(&dir.join("src").join("tessera.rs"), tessera_core::sdk::WASM_GUEST_RS)?;
            write(&dir.join(".gitignore"), "target/\nmod/*.wasm\n")?;
        }
        if let Some(l) = lib_id {
            println!("tessera: with {l} (the game's library), called by name");
        } else if games != "*" {
            println!("tessera: no library for {games} installed (an official preset brings one, when there is one)");
        }
        println!("tessera: new {} mod {id} in {}", if lua { "Lua" } else { "WebAssembly" }, dir.display());
        println!("  cd {}", dir.display());
        println!("  tessera dev --factice     # tries it in a stand-in game");
        println!("  tessera dev               # with the game started through Tessera: replaced at each change");
        return Ok(());
    }
    let dev = game_lib.as_ref().map(|l| dev_files(l, if c { "h" } else { "rs" })).unwrap_or_default();
    let mut manifest_text = manifest(id, games, &entry);
    if let Some(l) = game_lib.as_ref().filter(|_| !dev.is_empty()) {
        manifest_text.push_str(&format!("# The game's library, from its official preset: loaded before this mod.\nrequires = {}\n", l.id));
    }
    write(&dir.join("mod").join("manifest.txt"), &manifest_text)?;
    for f in &dev {
        let to = dir.join("src").join(f.file_name().unwrap_or_default());
        fs::create_dir_all(dir.join("src")).map_err(|e| format!("{}: {e}", dir.display()))?;
        fs::copy(f, &to).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    if c {
        write(&dir.join("src").join("mod.c"), &c_source(id))?;
        write(&dir.join("src").join("tessera.h"), tessera_core::sdk::C_HEADER)?;
        write(&dir.join("build.cmd"), &c_build(&lib))?;
        write(&dir.join(".gitignore"), "build/\nmod/*.dll\n")?;
    } else {
        write(&dir.join("Cargo.toml"), &rust_cargo(id, &lib))?;
        let module = dev.first().and_then(|f| f.file_stem()).map(|s| s.to_string_lossy().into_owned());
        let source = match (&game_lib, module) {
            (Some(l), Some(module)) => rust_lib_with(id, &l.id, &module),
            _ => rust_lib(id),
        };
        write(&dir.join("src").join("lib.rs"), &source)?;
        write(&dir.join(".gitignore"), "target/\nmod/*.dll\n")?;
        tessera_core::sdk::write(&dir.join(".tessera-sdk"))?;
    }
    match (&game_lib, games) {
        (Some(l), _) if !dev.is_empty() => println!("tessera: with {} (the game's library): {} in src", l.id, dev.iter().filter_map(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).collect::<Vec<_>>().join(", ")),
        (_, "*") => {}
        (_, g) => println!("tessera: no library for {g} installed (an official preset brings one, when there is one)"),
    }
    let shown = fs::canonicalize(&dir).map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string()).unwrap_or_else(|_| dir.display().to_string());
    println!("tessera: new mod {id} in {shown}");
    println!("  cd {shown}");
    println!("  tessera dev --factice     # builds it and tries it in a stand-in game");
    println!("  tessera dev               # with the game started through Tessera: replaced at each change");
    Ok(())
}

/// A mod project: its folder, the folder of its manifest, the manifest.
struct Project {
    root: PathBuf,
    mod_dir: PathBuf,
    manifest: Manifest,
}

impl Project {
    fn open(root: &Path) -> Result<Project, String> {
        let root = fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
        let root = PathBuf::from(root.to_string_lossy().trim_start_matches(r"\\?\"));
        let mod_dir = if root.join("mod").join("manifest.txt").is_file() { root.join("mod") } else { root.clone() };
        let text = fs::read_to_string(mod_dir.join("manifest.txt")).map_err(|_| format!("{}: no manifest.txt here nor in mod\\", root.display()))?;
        let manifest = Manifest::parse(&text);
        if manifest.id.is_empty() || manifest.entry.is_empty() {
            return Err(format!("{}: the manifest needs an id and an entry", mod_dir.display()));
        }
        Ok(Project { root, mod_dir, manifest })
    }

    /// Builds the entry (a DLL, a WebAssembly module; a script is as it is); where it is.
    fn build(&self) -> Result<PathBuf, String> {
        let entry = &self.manifest.entry;
        let ext = tessera_sdk::runtime::extension(entry).unwrap_or_default();
        if ext == "lua" {
            let script = self.mod_dir.join(entry);
            return script.is_file().then_some(script).ok_or_else(|| format!("{entry} is not in {}", self.mod_dir.display()));
        }
        if ext == "wasm" && self.root.join("Cargo.toml").is_file() {
            let target = "wasm32-unknown-unknown";
            let status = Command::new("cargo")
                .args(["build", "--release", "--target", target, "--message-format", "short"])
                .current_dir(&self.root)
                .status()
                .map_err(|e| format!("cargo not found ({e}): install Rust from https://rustup.rs"))?;
            if !status.success() {
                return Err(format!("the build failed (the first time, add the target: rustup target add {target})"));
            }
            let mut places: Vec<PathBuf> = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).into_iter().collect();
            places.extend(self.root.ancestors().map(|a| a.join("target")));
            return places
                .into_iter()
                .map(|t| t.join(target).join("release").join(entry))
                .find(|p| p.is_file())
                .ok_or_else(|| format!("built, but no {entry} in target\\{target}\\release: is the [lib] name the entry's name?"));
        }
        if ext == "wasm" {
            // Built some other way (C, Zig, Go...): the module beside the manifest.
            let module = self.mod_dir.join(entry);
            return module.is_file().then_some(module).ok_or_else(|| format!("no Cargo.toml, and {entry} is not in {}: build it there", self.mod_dir.display()));
        }
        if self.root.join("Cargo.toml").is_file() {
            let cargo_toml = fs::read_to_string(self.root.join("Cargo.toml")).unwrap_or_default();
            if cargo_toml.contains(".tessera-sdk") && tessera_core::sdk::write(&self.root.join(".tessera-sdk"))? {
                println!("tessera: the SDK in .tessera-sdk updated to this Tessera's");
            }
            let status = Command::new("cargo")
                .args(["build", "--release", "--message-format", "short"])
                .current_dir(&self.root)
                .status()
                .map_err(|e| format!("cargo not found ({e}): install Rust from https://rustup.rs"))?;
            if !status.success() {
                return Err("the build failed".into());
            }
            // The target folder: CARGO_TARGET_DIR, or the nearest `target` up from the project
            // (a project in a workspace builds into the workspace's).
            let mut places: Vec<PathBuf> = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).into_iter().collect();
            places.extend(self.root.ancestors().map(|a| a.join("target")));
            places
                .into_iter()
                .map(|t| t.join("release").join(entry))
                .find(|p| p.is_file())
                .ok_or_else(|| format!("built, but no {entry} in target\\release: is the [lib] name the entry's name?"))
        } else if self.root.join("build.cmd").is_file() {
            use std::os::windows::process::CommandExt;
            // By its full path: cmd does not always look in the current folder.
            let script = self.root.join("build.cmd");
            let status = Command::new("cmd")
                .raw_arg(format!("/d /s /c \"\"{}\"\"", script.display()))
                .current_dir(&self.root)
                .status()
                .map_err(|e| format!("build.cmd: {e}"))?;
            if !status.success() {
                return Err("build.cmd failed".into());
            }
            let dll = self.mod_dir.join(entry);
            dll.is_file().then_some(dll).ok_or_else(|| format!("build.cmd ran, but {entry} is not in {}", self.mod_dir.display()))
        } else {
            Err(format!("{}: no Cargo.toml and no build.cmd: nothing to build with", self.root.display()))
        }
    }

    /// Copies the mod into the mods folder, the built DLL as its entry; the installed folder.
    fn install(&self, dll: &Path) -> Result<PathBuf, String> {
        let id = &self.manifest.id;
        let mods = mods_dir();
        let dest = mods.join(id);
        if !dest.is_dir() && mods.join(format!("_{id}")).is_dir() {
            return Err(format!("{id} is switched off in the app (folder _{id}): switch it on, then run tessera dev again"));
        }
        fs::create_dir_all(&dest).map_err(|e| format!("{}: {e}", dest.display()))?;
        copy_tree(&self.mod_dir, &dest, &self.manifest.entry)?;
        replace_dll(dll, &dest.join(&self.manifest.entry))?;
        Ok(dest)
    }

    /// What the project's sources look like now: a change in it means a rebuild.
    fn fingerprint(&self) -> (usize, u64, SystemTime) {
        let mut acc = (0usize, 0u64, SystemTime::UNIX_EPOCH);
        walk(&self.root, &mut acc);
        acc
    }
}

fn walk(dir: &Path, acc: &mut (usize, u64, SystemTime)) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        let Ok(meta) = e.metadata() else { continue };
        if meta.is_dir() {
            if !matches!(name.as_str(), "target" | ".tessera-sdk" | ".git" | "build" | ".loaded") {
                walk(&e.path(), acc);
            }
            continue;
        }
        if [".dll", ".pdb", ".lib", ".exp", ".obj", ".txt.tmp"].iter().any(|x| name.ends_with(x)) || name == "settings.txt" {
            continue;
        }
        acc.0 += 1;
        acc.1 = acc.1.wrapping_add(meta.len());
        acc.2 = acc.2.max(meta.modified().unwrap_or(SystemTime::UNIX_EPOCH));
    }
}

/// Copies `from` into `to`, but not `skip` (the DLL, copied apart), `.loaded`, and not a
/// `settings.txt` already in `to` (the player's own values).
fn copy_tree(from: &Path, to: &Path, skip: &str) -> Result<(), String> {
    for e in fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?.flatten() {
        let name = e.file_name();
        let n = name.to_string_lossy();
        if n.eq_ignore_ascii_case(skip) || n == ".loaded" || (n.eq_ignore_ascii_case("settings.txt") && to.join(&name).exists()) {
            continue;
        }
        let (src, dst) = (e.path(), to.join(&name));
        if src.is_dir() {
            fs::create_dir_all(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
            copy_tree(&src, &dst, "")?;
        } else {
            fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        }
    }
    Ok(())
}

/// Puts the new DLL in place. One the game has loaded cannot be overwritten, but it can be
/// moved away: then it goes to `.loaded\`.
fn replace_dll(from: &Path, to: &Path) -> Result<(), String> {
    if fs::copy(from, to).is_ok() {
        return Ok(());
    }
    let dir = to.parent().unwrap_or(Path::new(".")).join(".loaded");
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let name = to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    fs::rename(to, dir.join(format!("old-{stamp}-{name}"))).map_err(|e| format!("{}: in use and cannot be moved away ({e})", to.display()))?;
    fs::copy(from, to).map(|_| ()).map_err(|e| format!("{}: {e}", to.display()))
}

/// Prints the host's log from its current end, as it grows, on a thread of its own.
fn follow_log(from_start: bool) {
    let path = host_log();
    std::thread::spawn(move || {
        let mut pos = if from_start { 0 } else { fs::metadata(&path).map(|m| m.len()).unwrap_or(0) };
        let mut partial = String::new();
        loop {
            if let Ok(mut f) = fs::File::open(&path) {
                let len = f.metadata().map(|m| m.len()).unwrap_or(0);
                if len < pos {
                    pos = 0; // a new log
                }
                if len > pos && f.seek(SeekFrom::Start(pos)).is_ok() {
                    let mut buf = Vec::new();
                    if f.read_to_end(&mut buf).is_ok() {
                        pos += buf.len() as u64;
                        partial.push_str(&String::from_utf8_lossy(&buf));
                        while let Some(i) = partial.find('\n') {
                            let line: String = partial.drain(..=i).collect();
                            println!("  | {}", line.trim_end());
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    });
}

/// `tessera log [-n <lines>] [-f]`: the end of the host's log; with -f, then what is added.
pub fn log(args: &[String]) -> Result<(), String> {
    let path = host_log();
    let n: usize = flag(args, "-n").and_then(|v| v.parse().ok()).unwrap_or(40);
    let text = fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    println!("tessera: {}", path.display());
    for l in &lines[lines.len().saturating_sub(n)..] {
        println!("  | {l}");
    }
    if args.iter().any(|a| a == "-f") {
        follow_log(false);
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }
    Ok(())
}

/// The stand-in game for `--factice`: dummy-game.exe beside tessera.exe, started paused with
/// the host, in a job that closes it when `tessera dev` ends.
fn start_factice(game: &str) -> Result<FactiseGame, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("dummy-game.exe");
    if !exe.is_file() {
        return Err(format!("{} is missing: it is built with Tessera (cargo build --release)", exe.display()));
    }
    let host = crate::stage_host(game, &[], "")?;
    let started = crate::inject::start_suspended(&exe, &["86400".to_string()])?;
    let job = crate::inject::kill_with_me(&started);
    let report = crate::inject::load_then(started.pid, &host, || {});
    started.resume();
    println!("tessera: stand-in game started (pid {}), as {game}: {}", started.pid, report?);
    Ok(FactiseGame { _started: started, _job: job })
}

struct FactiseGame {
    _started: crate::inject::Started,
    _job: Option<crate::inject::Job>,
}

/// `tessera dev`: builds, installs, and replaces the mod in the running game at each change.
pub fn dev(args: &[String]) -> Result<(), String> {
    let folder = args.first().filter(|a| !a.starts_with("--")).map_or(Path::new("."), |a| Path::new(a.as_str()));
    if args.iter().any(|a| a == "--help") {
        return Err(DEV_USAGE.into());
    }
    let factice = args.iter().any(|a| a == "--factice");
    let until = flag(args, "--for").and_then(|s| s.parse::<u64>().ok()).map(|s| Instant::now() + Duration::from_secs(s));
    let mut project = Project::open(folder)?;
    let id = project.manifest.id.clone();
    let game = flag(args, "--game").map(str::to_string).unwrap_or_else(|| {
        let first = tessera_sdk::list(&project.manifest.games).into_iter().next().unwrap_or_default();
        if first.is_empty() || first == "*" {
            "factice".into()
        } else {
            first
        }
    });
    println!("tessera: {id} from {}; changes are rebuilt and replaced in the game (Ctrl+C to stop)", project.root.display());
    follow_log(false);

    let mut game_proc = None;
    let mut seen = project.fingerprint();
    let mut first = true;
    loop {
        if !first {
            // Waits for a change, then for the files to settle.
            loop {
                if until.is_some_and(|u| Instant::now() > u) {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(400));
                let now = project.fingerprint();
                if now != seen {
                    std::thread::sleep(Duration::from_millis(300));
                    break;
                }
            }
            println!("tessera: a change: building again");
            project = Project::open(&project.root.clone())?;
        }
        let t = Instant::now();
        match project.build().and_then(|dll| project.install(&dll)) {
            Err(e) if first && until.is_none() && !factice => eprintln!("tessera: {e}; fix it and save: dev keeps watching"),
            Err(e) => eprintln!("tessera: {e}; the game keeps the build it has"),
            Ok(dest) => {
                println!("tessera: built and installed in {:.1} s ({})", t.elapsed().as_secs_f32(), dest.display());
                if factice && game_proc.is_none() {
                    // A new stand-in game loads the mods folder, this mod with it.
                    game_proc = Some(start_factice(&game)?);
                } else {
                    let line = format!("reload {}", dest.display());
                    match crate::ask("host", &line) {
                        Ok(answer) => println!("tessera: in the game: {}", answer.trim()),
                        Err(_) if first => println!("tessera: no game is running with Tessera: {id} loads at its next start (tessera run / launch), and is replaced at each change after that"),
                        Err(_) => println!("tessera: no game is running with Tessera: {id} will load at its next start"),
                    }
                }
            }
        }
        first = false;
        seen = project.fingerprint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        assert!(usable_id("my-mod2"));
        assert!(!usable_id("My-mod"));
        assert!(!usable_id("2mod"));
        assert!(!usable_id("a"));
        assert!(!usable_id("a_b"));
    }

    #[test]
    fn templates_name_the_entry() {
        let m = Manifest::parse(&manifest("my-mod", "*", "my_mod.dll"));
        assert_eq!((m.id.as_str(), m.entry.as_str(), m.games.as_str()), ("my-mod", "my_mod.dll", "*"));
        assert!(m.setting_errors.is_empty(), "{:?}", m.setting_errors);
        assert!(rust_cargo("my-mod", "my_mod").contains("name = \"my_mod\""));
        assert!(c_build("my_mod").contains("/Fe:mod\\my_mod.dll"));
    }
}
