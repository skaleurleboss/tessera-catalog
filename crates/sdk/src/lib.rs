//! The interface between the Tessera host (injected into the game) and a mod.
//!
//! A mod is a DLL that exports
//! `extern "C" fn tessera_mod_init(api: *const TesseraApi, mod_dir: *const c_char) -> i32`
//! (0 = loaded). The same layout is in `sdk/tessera.h` for C and C++ mods.

pub mod call;
pub mod channel;
pub mod hook;
pub mod modkit;
pub mod natives;
pub mod pe;
pub mod plan;
pub mod runtime;
pub mod settings;
pub mod signatures;
pub mod version;

use std::ffi::{c_char, c_void, CStr, CString};

/// Bumped whenever [`TesseraApi`] changes in a way old mods would misread.
pub const ABI_VERSION: u32 = 1;

/// Additions at the end of [`TesseraApi`] that keep [`ABI_VERSION`]: a mod built against an
/// older SDK reads the start of the struct and never sees them. 0: up to `write_memory`;
/// 1: `abi_minor`, `game_version`, `get_interface`, `register_interface`.
pub const ABI_MINOR: u32 = 1;

/// The name of the function every mod exports.
pub const INIT_SYMBOL: &[u8] = b"tessera_mod_init\0";

/// What the host hands a mod. Valid for the life of the process.
#[repr(C)]
pub struct TesseraApi {
    pub abi_version: u32,
    /// The game profile the loader was started with (`"gta5-enhanced"`, ...), NUL-terminated.
    pub game_id: *const c_char,
    /// Where the game's main module is loaded, and its size in bytes.
    pub module_base: usize,
    pub module_size: usize,
    /// One line in the host's log, prefixed with the mod's id.
    pub log: unsafe extern "C" fn(mod_id: *const c_char, message: *const c_char),
    /// The first address in the main module matching a pattern like `"48 8B 05 ?? ?? ?? ??"`,
    /// or 0 when nothing matches (or the pattern is malformed).
    pub find_pattern: unsafe extern "C" fn(pattern: *const c_char) -> usize,
    /// Writes `len` bytes at `address` whatever its page protection, and restores it.
    /// Returns 1 when written.
    pub write_memory: unsafe extern "C" fn(address: usize, bytes: *const c_void, len: usize) -> i32,
    // ---- ABI_MINOR 1 (a host older than that ends the struct above) ----
    pub abi_minor: u32,
    /// The game executable's file version (`"1.0.1158.16"`), or `""` when it has none.
    pub game_version: *const c_char,
    /// An interface another mod (usually the game's backend) registered under `name`, or null.
    pub get_interface: unsafe extern "C" fn(name: *const c_char) -> *const c_void,
    /// Publishes `table` under `name` for the life of the process. 1 when registered, 0 when
    /// the name is taken or malformed. `table` must stay valid until the process ends.
    pub register_interface: unsafe extern "C" fn(name: *const c_char, table: *const c_void) -> i32,
}

// SAFETY: the host fills it once and never changes it; `game_id` points at a string kept for
// the life of the process, and the functions may be called from any thread.
unsafe impl Send for TesseraApi {}
unsafe impl Sync for TesseraApi {}

/// The type of a mod's `tessera_mod_init`.
pub type InitFn = unsafe extern "C" fn(api: *const TesseraApi, mod_dir: *const c_char) -> i32;

/// A safe wrapper for mods written in Rust.
pub struct Api<'a> {
    raw: &'a TesseraApi,
    id: CString,
    minor: u32,
}

/// The ABI minor of the host that owns `raw`: asked of the module its `log` function is in.
/// Hosts before 1.1 have no `tessera_host_abi_minor` export and a shorter struct, so 0 then,
/// and the 1.1 fields are never read.
fn host_minor(raw: &TesseraApi) -> u32 {
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleHandleExW, GetProcAddress, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    };
    let mut module = std::ptr::null_mut();
    // SAFETY: an address inside the host; the handle is not counted, nothing to release.
    unsafe {
        let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        if GetModuleHandleExW(flags, raw.log as usize as *const u16, &mut module) == 0 {
            return 0;
        }
        match GetProcAddress(module, c"tessera_host_abi_minor".as_ptr().cast()) {
            None => 0,
            Some(f) => {
                let f: extern "C" fn() -> u32 = std::mem::transmute(f);
                // The export says the struct is long enough to hold the field; both must agree.
                f().min(raw.abi_minor)
            }
        }
    }
}

impl<'a> Api<'a> {
    /// # Safety
    /// `raw` must be the pointer the host passed to `tessera_mod_init`.
    pub unsafe fn new(raw: *const TesseraApi, mod_id: &str) -> Option<Self> {
        let raw = raw.as_ref()?;
        if raw.abi_version != ABI_VERSION {
            return None;
        }
        let minor = host_minor(raw);
        Some(Self { raw, id: CString::new(mod_id).ok()?, minor })
    }

    pub fn game_id(&self) -> String {
        // SAFETY: the host keeps a NUL-terminated string alive for the process.
        unsafe { CStr::from_ptr(self.raw.game_id) }.to_string_lossy().into_owned()
    }

    /// The host's minor ABI: what it appended to the struct (see [`ABI_MINOR`]).
    pub fn abi_minor(&self) -> u32 {
        self.minor
    }

    /// The game executable's file version, `None` when it has none or the host is older.
    pub fn game_version(&self) -> Option<String> {
        if self.abi_minor() < 1 || self.raw.game_version.is_null() {
            return None;
        }
        // SAFETY: the host keeps a NUL-terminated string alive for the process.
        let v = unsafe { CStr::from_ptr(self.raw.game_version) }.to_string_lossy().into_owned();
        (!v.is_empty()).then_some(v)
    }

    /// The table registered under `name`, if any. The caller knows its layout from the name.
    pub fn get_interface(&self, name: &str) -> Option<*const c_void> {
        if self.abi_minor() < 1 {
            return None;
        }
        let name = CString::new(name).ok()?;
        // SAFETY: NUL-terminated name; the host only reads it.
        let p = unsafe { (self.raw.get_interface)(name.as_ptr()) };
        (!p.is_null()).then_some(p)
    }

    /// Publishes `table` under `name`.
    ///
    /// # Safety
    /// `table` must point at a struct of the layout `name` promises, valid for the process.
    pub unsafe fn register_interface(&self, name: &str, table: *const c_void) -> bool {
        if self.abi_minor() < 1 {
            return false;
        }
        let Ok(name) = CString::new(name) else { return false };
        (self.raw.register_interface)(name.as_ptr(), table) == 1
    }

    pub fn module(&self) -> (usize, usize) {
        (self.raw.module_base, self.raw.module_size)
    }

    pub fn log(&self, message: &str) {
        let Ok(message) = CString::new(message.replace('\0', " ")) else { return };
        // SAFETY: both strings are NUL-terminated and live through the call.
        unsafe { (self.raw.log)(self.id.as_ptr(), message.as_ptr()) }
    }

    pub fn find_pattern(&self, pattern: &str) -> Option<usize> {
        let pattern = CString::new(pattern).ok()?;
        // SAFETY: NUL-terminated pattern, read-only scan by the host.
        let at = unsafe { (self.raw.find_pattern)(pattern.as_ptr()) };
        (at != 0).then_some(at)
    }

    /// # Safety
    /// Writing into the game's memory can crash it; the address must be one the mod understands.
    pub unsafe fn write_memory(&self, address: usize, bytes: &[u8]) -> bool {
        (self.raw.write_memory)(address, bytes.as_ptr().cast(), bytes.len()) == 1
    }
}

/// Reads a mod's `manifest.txt`: `key = value` lines, `#` comments.
pub fn parse_manifest(text: &str) -> Vec<(String, String)> {
    // A file saved as "UTF-8 with BOM" (Notepad, PowerShell 5) starts with U+FEFF.
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect()
}

/// Whether a manifest's `games` value (`*` or a comma list) includes `game`.
pub fn manifest_targets(games: &str, game: &str) -> bool {
    games.split(',').map(str::trim).any(|g| g == "*" || g.eq_ignore_ascii_case(game))
}

/// The comma-separated items of a manifest value, trimmed, empty ones left out.
pub fn list(value: &str) -> Vec<String> {
    value.split(',').map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).collect()
}

/// A mod's manifest, read once: the fields every part of Tessera looks at.
#[derive(Debug, Clone, Default)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    /// Profile ids, or `*`.
    pub games: String,
    pub entry: String,
    /// `backend`: loaded before every other mod, so it can register the game's interfaces.
    pub kind: String,
    /// Game file versions the mod is made for (`builds = 1.0.1158.16, ...`); empty = any.
    pub builds: Vec<String>,
    /// Mods that must be loaded first, each with an optional version range
    /// (`requires = gta6-backend >=1.2, natives`): without them, this mod is not loaded.
    pub requires: Vec<Dep>,
    /// Mods it works better with: their absence is only a warning (`recommends = ...`).
    pub recommends: Vec<Dep>,
    /// Mods it is known to clash with: both are loaded, with a warning (`conflicts = ...`).
    pub conflicts: Vec<Dep>,
    /// Mods it cannot run beside: while one of them (in that range) is loaded, this mod is not
    /// (`breaks = old-trainer <2`).
    pub breaks: Vec<Dep>,
    /// Mods to load before or after this one when they are there, without needing them
    /// (`after = camera-tools`, `before = hud`).
    pub after: Vec<String>,
    pub before: Vec<String>,
    /// Why, for a mod named in a dependency list (`reason.old-trainer = both patch the clock`).
    pub reasons: Vec<(String, String)>,
    /// The lowest host [`ABI_MINOR`] the mod needs (`abi = 1`).
    pub abi_minor: u32,
    /// What the player can set, shown as a form in the app (`setting.<name> = ...`, see
    /// [`settings`]); the values are in `settings.txt` in the mod's folder.
    pub settings: Vec<settings::Setting>,
    /// Errors in the `setting.*` lines: such a line is left out of the form.
    pub setting_errors: Vec<String>,
    /// Where the app asks for the latest version (`update_url = https://...`, a JSON
    /// `{"latest": "1.3.0", "homepage": "...", "notes": "..."}`).
    pub update_url: String,
}

/// One entry of a dependency list: a mod id and the versions accepted (empty = any).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dep {
    pub id: String,
    pub range: String,
}

impl Dep {
    /// `id`, or `id <range>` (`gta6-backend >=1.2 <2`).
    pub fn parse(item: &str) -> Self {
        let item = item.trim();
        match item.split_once(char::is_whitespace) {
            Some((id, range)) => Self { id: id.to_string(), range: range.trim().to_string() },
            None => Self { id: item.to_string(), range: String::new() },
        }
    }

    /// Whether `version` is accepted; a malformed range accepts nothing.
    pub fn accepts(&self, version: &str) -> bool {
        version::in_range(&self.range, version).unwrap_or(false)
    }
}

impl std::fmt::Display for Dep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.range.is_empty() {
            f.write_str(&self.id)
        } else {
            write!(f, "{} {}", self.id, self.range)
        }
    }
}

impl Manifest {
    pub fn parse(text: &str) -> Self {
        let m = parse_manifest(text);
        let get = |k: &str| m.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()).unwrap_or_default();
        let deps = |k: &str| list(&get(k)).iter().map(|d| Dep::parse(d)).collect();
        let (settings, setting_errors) = settings::declared(&m);
        let mut requires: Vec<Dep> = deps("requires");
        // A script or WebAssembly mod needs its runtime, as if it said so.
        if let Some(lib) = runtime::runtime_for(&get("entry")) {
            if !requires.iter().any(|d| d.id == lib) {
                requires.push(Dep { id: lib.to_string(), range: String::new() });
            }
        }
        Self {
            id: get("id"),
            name: get("name"),
            version: get("version"),
            games: get("games"),
            entry: get("entry"),
            kind: get("kind").to_ascii_lowercase(),
            builds: list(&get("builds")),
            requires,
            recommends: deps("recommends"),
            conflicts: deps("conflicts"),
            breaks: deps("breaks"),
            after: list(&get("after")),
            before: list(&get("before")),
            reasons: m.iter().filter_map(|(k, v)| k.strip_prefix("reason.").map(|id| (id.to_string(), v.clone()))).collect(),
            abi_minor: get("abi").parse().unwrap_or(0),
            settings,
            setting_errors,
            update_url: get("update_url"),
        }
    }

    /// The reason given for `id` in a dependency list, if any.
    pub fn reason(&self, id: &str) -> Option<&str> {
        self.reasons.iter().find(|(i, _)| i.eq_ignore_ascii_case(id)).map(|(_, r)| r.as_str())
    }

    /// Mistakes in the dependency lists: a malformed version range, a mod naming itself.
    pub fn dependency_errors(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (key, list) in [("requires", &self.requires), ("recommends", &self.recommends), ("conflicts", &self.conflicts), ("breaks", &self.breaks)] {
            for d in list.iter() {
                if let Err(e) = version::in_range(&d.range, "0") {
                    out.push(format!("{key}: {e}"));
                }
                if d.id == self.id {
                    out.push(format!("{key}: names the mod itself"));
                }
            }
        }
        out
    }

    pub fn is_backend(&self) -> bool {
        self.kind == "backend"
    }

    /// Why this mod cannot be loaded into `game` at `game_version` by a host of `abi_minor`,
    /// or `None` when it can (requirements on other mods are checked by the host as it loads).
    pub fn refusal(&self, game: &str, game_version: Option<&str>, abi_minor: u32) -> Option<String> {
        if self.id.is_empty() || self.id.contains(['\\', '/', ':', '.']) {
            return Some(format!("not a usable id: {:?}", self.id));
        }
        if self.entry.is_empty() || self.entry.contains(['\\', '/']) {
            return Some("entry must be a file name in the mod's folder".into());
        }
        if !runtime::is_dll(&self.entry) && runtime::runtime_for(&self.entry).is_none() {
            let known: Vec<String> = runtime::RUNTIMES.iter().map(|(e, _)| format!(".{e}")).collect();
            return Some(format!("entry {}: a .dll, or a file a runtime runs ({})", self.entry, known.join(", ")));
        }
        if !manifest_targets(&self.games, game) {
            return Some(format!("made for {:?}, not {game}", self.games));
        }
        if !self.builds.is_empty() && !version::matches(&self.builds, game_version) {
            return Some(format!("made for builds {}, not {}", self.builds.join(", "), game_version.unwrap_or("(no version)")));
        }
        if let Some(e) = self.dependency_errors().into_iter().next() {
            return Some(format!("manifest.txt: {e}"));
        }
        if self.abi_minor > abi_minor {
            return Some(format!("needs host ABI 1.{}, this host is 1.{abi_minor}", self.abi_minor));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest() {
        assert_eq!(parse_manifest("\u{feff}id = x")[0].0, "id");
        let m = parse_manifest("id = hello # the id\n\n# x\ngames = gta5-enhanced, other\nentry=hello.dll");
        assert_eq!(m[0], ("id".into(), "hello".into()));
        assert_eq!(m[2], ("entry".into(), "hello.dll".into()));
        assert!(manifest_targets(&m[1].1, "GTA5-Enhanced"));
        assert!(!manifest_targets(&m[1].1, "gta5"));
        assert!(manifest_targets("*", "anything"));
    }

    #[test]
    fn manifest_struct() {
        let m = Manifest::parse("id = b\nentry = b.dll\ngames = g\nkind = Backend\nbuilds = 1.0.0.1, 1.0.0.2\nrequires = a\nabi = 1");
        assert!(m.is_backend());
        assert_eq!(m.requires, vec![Dep { id: "a".into(), range: String::new() }]);
        assert_eq!(m.refusal("g", Some("1.0.0.2"), 1), None);
        assert!(m.refusal("g", Some("1.0.0.3"), 1).is_some());
        assert!(m.refusal("g", None, 1).is_some());
        assert!(m.refusal("g", Some("1.0.0.1"), 0).is_some());
        assert!(m.refusal("other", Some("1.0.0.1"), 1).is_some());
        // An old manifest (no builds, no abi) loads as before.
        let old = Manifest::parse("id = hello\ngames = *\nentry = hello.dll");
        assert_eq!(old.refusal("gta5-enhanced", None, 1), None);
        assert!(!old.is_backend());
        // A Lua mod needs its runtime.
        let lua = Manifest::parse("id = s\ngames = *\nentry = main.lua\nrequires = gta5-lib");
        assert_eq!(lua.requires.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["gta5-lib", "lua-lib"]);
        assert_eq!(lua.refusal("g", None, 1), None);
        assert!(Manifest::parse("id = s\ngames = *\nentry = main.py").refusal("g", None, 1).is_some());
    }
}
