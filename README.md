# Tessera (working name)

A mod loader for any Windows game: start it, start the game, and it loads its host into the
game, which pauses the game from inside while the mods that are on load, then lets it go on
(on its own: closing or killing tessera.exe meanwhile never leaves the game frozen).

- `tessera.exe`: the command line (wait, pause, load, resume; list and install mods).
- `tessera_host.dll`: loaded into the game; loads each mod and hands it the API.
- `crates/sdk` (Rust) and `sdk/tessera.h` (C/C++): what a mod gets.
- `examples/hello`: the smallest mod.
- `libs/`: the game libraries official presets bring for mod makers (`gta5-lib`, `cs2-lib`),
  loaded only when a mod requires one (see [docs/libraries.md](docs/libraries.md)), and the
  runtimes that come with Tessera for mods that are not DLLs (`lua-lib`, `wasm-lib`).
- `profiles/*.txt`: the games known by name, as data (built into `tessera.exe`; more in
  `%LOCALAPPDATA%\Tessera\profiles\`). Grand Theft Auto VI is there as planned, until its PC
  release.
- `site/`: the website and the official preset catalog, published on
  https://tessera-loader.github.io/tessera/ (see [docs/presets.md](docs/presets.md)).
- `crates/dummy-game` and `scripts/e2e.ps1`: an end-to-end test that needs no game.

The desktop app (game presets, mods, launching, the Atelier) is built elsewhere; its builds,
with `tessera.exe` and the host, are in this repository's
[Releases](https://github.com/tessera-loader/tessera/releases).

No game's code or files are in this repository. What is known of a game's build (where its
native table is, its natives' names) is data beside the mod or library that needs it, for that
build only.

## Making a mod

```powershell
tessera new my-mod [--game gta5-enhanced] [--lua | --wasm | --c]   # a project to start from
cd my-mod
tessera dev --factice                   # builds it, tries it in a stand-in game, log live
tessera dev                             # with the game started through Tessera: each change
                                        # saved is rebuilt and replaced in the running game
tessera log -f                          # the host's log, followed
tessera new my-lib --library            # a library: functions for other mods, by name
tessera new try-it --lua --uses my-lib  # a Lua mod that calls it
tessera libs [<id>]                     # the libraries installed, their functions, how to call them
tessera doc [<topic>]                   # the guides, built into tessera.exe (French)
tessera <command> --help                # one command's options
```

In the app, the Atelier has Claude write a Lua mod, a Rust mod or a library from a description,
with the installed libraries' functions in front of it.

A Rust mod is a start function and `tessera_sdk::mod_main!(start)`: the id comes from the
manifest, panics go to the log instead of crashing the game, and what the mod made through
`tessera_sdk::modkit::Mod` (hooks, threads, channels) is undone when it is replaced. Hooks:
`tessera_sdk::hook` (inline, import table, vtable or any pointer slot). Guide, in French:
[docs/premier-mod.md](docs/premier-mod.md).

A mod need not be a DLL: `entry = main.lua` is run by `lua-lib` (Lua 5.4) and
`entry = my_mod.wasm` by `wasm-lib` (WebAssembly, from any language that compiles to it). Both
runtimes come with Tessera and load only when such a mod is there. Every game library answers
calls by the names of its functions (`tessera_sdk::call`, `call.<id>`), so Lua, WebAssembly,
C and Rust mods reach it the same way. In French: [docs/langages.md](docs/langages.md).

## Build

```powershell
cargo build --release
```

## Use

```powershell
tessera install examples\hello\mod      # after copying target\release\hello.dll into it
tessera list
tessera launch gta5-enhanced            # starts GTA V story mode (-nobattleye) and loads the mods
tessera run gta5-enhanced               # or: waits, then start the game yourself
tessera run --exe Game.exe --game mygame --block AntiCheat.exe
tessera profiles                        # games known, supported or planned
tessera verify gta5-enhanced            # the executable's version and signer, and the profile's verdict
tessera check examples\hello\mod        # a mod's manifest as the host reads it
tessera plan gta5-enhanced              # which installed mods would load, in what order, and why not
tessera start D:\Games\Game.exe          # starts the game paused, loads the mods before its first line
tessera proxy install mygame            # version.dll in the game's folder: mods without tessera.exe
tessera crashes                         # the latest crash reports, with the mod suspected
tessera new / dev / log                 # making mods: see "Making a mod" above
```

Ways to load, besides waiting for the game:

- `tessera start <Game.exe>`, or `launch = suspended` in a profile: Tessera starts the
  executable itself, paused, and the mods are in before the game runs a single line of its
  code (as SKSE and Reloaded-II do). Not for a game that must go through its launcher.
- `load_at = <dll>!<function>` in a profile (or `--load-at`): the mods load the first time the
  game calls that imported function (as Unity Doorstop and Ultimate ASI Loader time it).
- `tessera proxy install <profile>`: Tessera's `version.dll` in the game's folder; Windows loads
  it into the game at every start, no injection, no administrator rights (as MelonLoader,
  BepInEx and UE4SS do). Refused for a profile with an anti-cheat or a game that needs a switch
  such as `-insecure`, since the DLL loads on online starts too. `tessera proxy remove` undoes it.

When the game crashes, the host writes `bin\crashes\crash-<time>.txt` (the exception, the
module it happened in, the mods found on the crashing thread's stack) and a minidump. A game
that installs its own crash handler after the host replaces it: then nothing is written.

A profile can gate the executable: `signer` (its Authenticode publisher must be this one)
and `builds` (its file version must be listed); `status = planned` refuses the profile
outright. GTA V's profiles have no gate and behave as before.

Single-player only. `tessera run` refuses to inject while an anti-cheat process of the profile
runs (for GTA V: BattlEye), so start the game with the anti-cheat turned off, in story mode
(`tessera launch` passes Rockstar's own `-nobattleye`). Once mods are loaded, the host keeps
watching: if an anti-cheat process starts after all, it closes the game at once, before the
anti-cheat can see the mods.

Mods live in `%LOCALAPPDATA%\Tessera\mods\<id>\`: a `manifest.txt` and the mod's DLL.
A folder starting with `_` is off. The host's log is `%LOCALAPPDATA%\Tessera\bin\tessera.log`.

```
id = hello
name = Hello
version = 0.1.0
games = *              # profile ids, comma-separated, or * for any game
entry = hello.dll
# optional:
builds = 1.0.1158.16   # game file versions it is made for (1.0.1158.* for all of them); default any
kind = backend         # loaded before every other mod (a game's backend)
requires = gta6-backend >=1.2, natives  # needed, loaded first; a version range is optional
recommends = minimap   # works better with it: a warning when missing
conflicts = old-hud    # known to clash: both load, with a warning
breaks = old-trainer <2  # cannot run beside it: this mod is not loaded while it is
reason.old-trainer = both patch the clock   # shown with the message about that mod
after = camera-tools   # loaded after it when it is there (before = ... too), without needing it
abi = 1                # the host ABI minor it needs
update_url = https://example.org/hello.json  # {"latest": "1.3.0", "homepage": "...", "notes": "..."}
setting.speed = float 1.0 0.1..10 : Player speed   # bool, int, float, choice a|b|c, text
```

Version ranges are written as in Fabric: `1.2.3`, `>=1.2`, `<2`, `^1.2` (same first number),
`~1.2` (same first two), `1.x`, `*`; conditions separated by spaces must all hold, `|` separates
alternatives. Two copies of one mod: the newest version loads. Mods a mod ships with it go in
its `bundled\` folder. A load-order cycle is reported and never loaded blindly.

`setting.*` lines become a form in the app; the values are kept in `settings.txt` in the mod's
folder and read with `tessera_sdk::settings::Settings::load(mod_dir)` (or as `key = value` lines
from C). Byte patterns can live outside the code, per game and game version, in
`signatures\<game>[-<version>].txt` (`name = 48 8B 05 ?? ?? ?? ?? | +3 | rip`), read with
`Api::signature(mod_dir, name)`: a game update then needs a new file, not a new build.

When Windows refuses a mod's DLL, the host's log says why: the error, a DLL built for 32-bit,
or the DLLs it needs that are nowhere to be found. The mod's own folder is searched for them.

A mod's DLL exports `tessera_mod_init(const TesseraApi*, const char* mod_dir)` and returns 0
when it is loaded. The game stays paused until every mod's init has returned (20 s at most),
so a mod can patch the game before it runs.

ABI 1.1 appends to the API (mods built for 1.0 are unaffected): the game's file version,
and an interface registry, through which a game's backend publishes tables such as
`natives.v1` (`crates/sdk/src/natives.rs`, `sdk/tessera.h`) for the other mods.
Mods are loaded with `LoadLibraryW`; why not from memory: `docs/in-memory-loading.md`.

Plugins run with the game's rights: install only mods you trust.

## Licence

MIT or Apache-2.0, at your choice.
