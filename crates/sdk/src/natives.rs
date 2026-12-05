//! Natives: the functions a game exposes to its own scripts, as a game-independent interface.
//!
//! Tessera itself knows no game's natives. A game's backend (a mod of `kind = backend`)
//! loads a table of them for the exact build that runs and registers a [`NativesV1`] under
//! [`NATIVES_V1`]; other mods find it with `Api::get_interface` and call natives by name or
//! hash. How a native is invoked is the backend's business (and differs per game); this
//! module only fixes the calling surface and the table file format.
//!
//! Table file (`natives-<build>.txt` in the backend's folder), one native per line:
//! `NAME HASH HANDLER_RVA [anything else: return and parameter types, signature]`, hash and
//! RVA in hex, `#` for comments. The table is data made from the game build it names, by
//! whoever has that build: it is never shipped with Tessera.

use std::collections::HashMap;
use std::ffi::c_char;

/// The name a [`NativesV1`] table is registered under.
pub const NATIVES_V1: &str = "natives.v1";

/// Invocation went through.
pub const OK: i32 = 0;
/// The backend has no way to call natives for this build (no table, or no invoker yet).
pub const E_UNAVAILABLE: i32 = -1;
/// No native with that hash in this build's table.
pub const E_UNKNOWN_NATIVE: i32 = -2;
/// Too many arguments or results for the backend.
pub const E_BAD_ARGS: i32 = -3;

/// What a backend registers under [`NATIVES_V1`]. `size` is `size_of::<NativesV1>()` of the
/// backend that filled it: fields may be appended later, read only those within `size`.
#[repr(C)]
pub struct NativesV1 {
    pub size: u32,
    /// [`OK`] when natives can be called, else why not ([`E_UNAVAILABLE`]).
    pub status: unsafe extern "C" fn() -> i32,
    /// A human-readable line on the state (`"build 1.2.3.4: 6400 natives, invoker missing"`),
    /// NUL-terminated, valid for the process.
    pub describe: unsafe extern "C" fn() -> *const c_char,
    /// The hash of the native named `name` in this build, 0 if none.
    pub resolve: unsafe extern "C" fn(name: *const c_char) -> u64,
    /// Calls native `hash` with `nargs` 64-bit arguments, writes up to `nout` 64-bit results.
    /// Must be called where the backend says (usually the game's script thread).
    pub invoke: unsafe extern "C" fn(hash: u64, args: *const u64, nargs: usize, out: *mut u64, nout: usize) -> i32,
}

/// One line of a natives table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Native {
    pub name: String,
    pub hash: u64,
    /// Where its handler is, from the game module's base.
    pub rva: u64,
    /// The rest of the line (types, signature), as written.
    pub rest: String,
}

/// A build's natives table, by name and by hash.
#[derive(Debug, Default)]
pub struct NativeTable {
    pub natives: Vec<Native>,
    by_name: HashMap<String, usize>,
    by_hash: HashMap<u64, usize>,
}

impl NativeTable {
    /// Reads a table; a malformed line is an error naming its number.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut t = Self::default();
        for (i, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let mut f = line.splitn(4, char::is_whitespace).filter(|s| !s.is_empty());
            let bad = || format!("line {}: expected NAME HASH RVA ...", i + 1);
            let name = f.next().ok_or_else(bad)?.to_string();
            let hex = |s: Option<&str>| s.and_then(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok());
            let hash = hex(f.next()).ok_or_else(bad)?;
            let rva = hex(f.next()).ok_or_else(bad)?;
            let rest = f.next().unwrap_or("").trim().to_string();
            if t.by_hash.contains_key(&hash) {
                return Err(format!("line {}: hash {hash:016X} twice", i + 1));
            }
            t.by_name.insert(name.clone(), t.natives.len());
            t.by_hash.insert(hash, t.natives.len());
            t.natives.push(Native { name, hash, rva, rest });
        }
        Ok(t)
    }

    pub fn by_name(&self, name: &str) -> Option<&Native> {
        self.by_name.get(name).map(|&i| &self.natives[i])
    }

    pub fn by_hash(&self, hash: u64) -> Option<&Native> {
        self.by_hash.get(&hash).map(|&i| &self.natives[i])
    }

    pub fn len(&self) -> usize {
        self.natives.len()
    }

    pub fn is_empty(&self) -> bool {
        self.natives.is_empty()
    }
}

/// The file a backend looks for: `natives-<build>.txt`.
pub fn table_file_name(build: &str) -> String {
    format!("natives-{build}.txt")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse() {
        // Synthetic names and numbers: no game's.
        let t = NativeTable::parse("# header\nTEST_A 00000000000000AA 1000 int (int x)\n\nTEST_B 0xBB 2000\n").unwrap();
        assert_eq!(t.len(), 2);
        assert_eq!(t.by_name("TEST_A").unwrap().hash, 0xAA);
        assert_eq!(t.by_hash(0xBB).unwrap().rva, 0x2000);
        assert_eq!(t.by_name("TEST_A").unwrap().rest, "int (int x)");
        assert!(NativeTable::parse("TEST_A zz 10").is_err());
        assert!(NativeTable::parse("A 1 1\nB 1 2").is_err());
        assert_eq!(table_file_name("1.2.3.4"), "natives-1.2.3.4.txt");
    }
}
