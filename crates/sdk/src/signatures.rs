//! Byte patterns kept outside the mod's code, one file per game (and per game version), as
//! UE4SS keeps its signatures: when an update moves a function, a new file fixes the mod
//! without rebuilding it.
//!
//! In the mod's folder, `signatures/<game>-<version>.txt` is read first, then
//! `signatures/<game>.txt`:
//!
//! ```text
//! world_ptr = 48 8B 05 ?? ?? ?? ?? 48 8B 48 08 | +3 | rip
//! clock     = 40 53 48 83 EC 20 8B 05 | +6 | rip
//! ```
//!
//! After the pattern, steps separated by `|`: `+N` or `-N` moves the address (decimal or
//! `0x`), `rip` follows the 32-bit displacement there (`address + 4 + disp`), `deref` reads the
//! pointer there.

use std::path::{Path, PathBuf};

/// The signature files tried for `game` at `version`, most precise first.
pub fn files(mod_dir: &Path, game: &str, version: Option<&str>) -> Vec<PathBuf> {
    let dir = mod_dir.join("signatures");
    let mut out = Vec::new();
    if let Some(v) = version.filter(|v| !v.is_empty()) {
        out.push(dir.join(format!("{game}-{v}.txt")));
    }
    out.push(dir.join(format!("{game}.txt")));
    out
}

/// The line for `name`: which file it came from, and its text.
pub fn lookup(mod_dir: &Path, game: &str, version: Option<&str>, name: &str) -> Result<(PathBuf, String), String> {
    let tried = files(mod_dir, game, version);
    for f in &tried {
        let Ok(text) = std::fs::read_to_string(f) else { continue };
        if let Some((_, v)) = crate::parse_manifest(&text).into_iter().find(|(k, _)| k.eq_ignore_ascii_case(name)) {
            return Ok((f.clone(), v));
        }
    }
    Err(format!("no signature {name} in {}", tried.iter().map(|f| f.display().to_string()).collect::<Vec<_>>().join(" or ")))
}

/// One step after the pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Add(i64),
    Rip,
    Deref,
}

/// The pattern and its steps.
pub fn parse(line: &str) -> Result<(String, Vec<Step>), String> {
    let mut parts = line.split('|').map(str::trim);
    let pattern = parts.next().unwrap_or("").to_string();
    if pattern.is_empty() {
        return Err("empty pattern".into());
    }
    let mut steps = Vec::new();
    for p in parts {
        let num = |s: &str| match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
            Some(h) => i64::from_str_radix(h, 16).ok(),
            None => s.parse().ok(),
        };
        steps.push(match p {
            "rip" => Step::Rip,
            "deref" => Step::Deref,
            _ if p.starts_with('+') => Step::Add(num(&p[1..]).ok_or_else(|| format!("not an offset: {p:?}"))?),
            _ if p.starts_with('-') => Step::Add(-num(&p[1..]).ok_or_else(|| format!("not an offset: {p:?}"))?),
            _ => return Err(format!("unknown step {p:?} (+N, -N, rip, deref)")),
        });
    }
    Ok((pattern, steps))
}

/// Whether `len` bytes at `address` can be read in this process.
fn readable(address: usize, len: usize) -> bool {
    use windows_sys::Win32::System::Memory::{VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_GUARD, PAGE_NOACCESS};
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: VirtualQuery only describes the page; it reads nothing at `address`.
    let n = unsafe { VirtualQuery(address as *const _, &mut info, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
    n != 0
        && info.State == MEM_COMMIT
        && info.Protect & (PAGE_NOACCESS | PAGE_GUARD) == 0
        && address.checked_add(len).is_some_and(|end| end <= info.BaseAddress as usize + info.RegionSize)
}

/// Applies `steps` to `address`, reading this process's memory for `rip` and `deref`.
pub fn apply(mut address: usize, steps: &[Step]) -> Result<usize, String> {
    for s in steps {
        address = match s {
            Step::Add(n) => address.checked_add_signed(*n as isize).ok_or("offset out of range")?,
            Step::Rip => {
                if !readable(address, 4) {
                    return Err(format!("rip: {address:#x} cannot be read"));
                }
                // SAFETY: the 4 bytes were just found readable.
                let disp = unsafe { std::ptr::read_unaligned(address as *const i32) };
                (address + 4).checked_add_signed(disp as isize).ok_or("rip out of range")?
            }
            Step::Deref => {
                if !readable(address, std::mem::size_of::<usize>()) {
                    return Err(format!("deref: {address:#x} cannot be read"));
                }
                // SAFETY: the pointer's bytes were just found readable.
                unsafe { std::ptr::read_unaligned(address as *const usize) }
            }
        };
    }
    Ok(address)
}

impl crate::Api<'_> {
    /// The address of the signature `name` for this game (see the module's description), with
    /// the mod's folder as given to `tessera_mod_init`.
    pub fn signature(&self, mod_dir: &Path, name: &str) -> Result<usize, String> {
        let (file, line) = lookup(mod_dir, &self.game_id(), self.game_version().as_deref(), name)?;
        let (pattern, steps) = parse(&line).map_err(|e| format!("{}: {name}: {e}", file.display()))?;
        let at = self.find_pattern(&pattern).ok_or_else(|| format!("{}: {name}: the pattern is not in the game", file.display()))?;
        apply(at, &steps).map_err(|e| format!("{}: {name}: {e}", file.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines() {
        assert_eq!(parse("48 8B 05 ?? | +3 | rip").unwrap(), ("48 8B 05 ??".to_string(), vec![Step::Add(3), Step::Rip]));
        assert_eq!(parse("90 | -0x10 | deref").unwrap().1, vec![Step::Add(-16), Step::Deref]);
        assert!(parse("90 | jump").is_err());
        assert!(parse(" | +1").is_err());
    }

    #[test]
    fn steps_on_real_memory() {
        // A rel32 displacement of 16 at `code`: the target is code + 4 + 16.
        let code: [u8; 8] = [16, 0, 0, 0, 0, 0, 0, 0];
        let at = code.as_ptr() as usize;
        assert_eq!(apply(at, &[Step::Rip]).unwrap(), at + 20);
        let value = 0x1234usize;
        let p = &value as *const usize as usize;
        assert_eq!(apply(p, &[Step::Deref]).unwrap(), 0x1234);
        assert!(apply(8, &[Step::Deref]).is_err());
    }

    #[test]
    fn files_by_version_first() {
        let dir = std::env::temp_dir().join(format!("tessera-sig-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("signatures")).unwrap();
        std::fs::write(dir.join("signatures").join("g.txt"), "a = 90 90\nb = 91").unwrap();
        std::fs::write(dir.join("signatures").join("g-1.2.txt"), "a = CC | +1").unwrap();
        assert_eq!(lookup(&dir, "g", Some("1.2"), "a").unwrap().1, "CC | +1");
        assert_eq!(lookup(&dir, "g", Some("1.2"), "b").unwrap().1, "91");
        assert_eq!(lookup(&dir, "g", None, "a").unwrap().1, "90 90");
        assert!(lookup(&dir, "g", None, "c").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
