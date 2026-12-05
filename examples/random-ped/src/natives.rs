//! Calling the game's script functions ("natives") of GTA V Enhanced 1158.16.
//!
//! The map from a native's published hash (nativedb) to its handler's address in this build is
//! OpenV's (MIT, `natives-1158.16.txt` beside the mod). A handler takes one call context: the
//! return pointer at +0x00, the argument count at +0x08, the arguments (8 bytes each) at +0x10.

use std::collections::HashMap;
use std::path::Path;

#[repr(C)]
pub struct Ctx {
    pub ret: *mut u64,
    pub arg_count: u32,
    _pad: u32,
    pub args: *mut u64,
    pub data_count: i32,
    // Room for the vector fix-up data some natives write after the call.
    _data: [u32; 128],
}

pub type Handler = unsafe extern "C" fn(*mut Ctx);

/// The natives this mod uses: published hash, name.
pub const USED: &[(u64, &str)] = &[
    (0x4F8644AF03D0E0D6, "PLAYER_ID"),
    (0xD80958FC74E988A6, "PLAYER_PED_ID"),
    (0x43A66C31C68491C0, "GET_PLAYER_PED"),
    (0x5E9564D8246B909A, "IS_PLAYER_PLAYING"),
    (0x49C32D60007AFA47, "IS_PLAYER_CONTROL_ON"),
    (0x00A1CADD00108836, "SET_PLAYER_MODEL"),
    (0x963D27A58DF860AC, "REQUEST_MODEL"),
    (0x98A4EB5D89A0C952, "HAS_MODEL_LOADED"),
    (0xE532F5D78798DAAB, "SET_MODEL_AS_NO_LONGER_NEEDED"),
    (0x45EEE61580806D63, "SET_PED_DEFAULT_COMPONENT_VARIATION"),
    (0x23F8F5FC7E8C4A6B, "GET_PED_NEARBY_PEDS"),
    (0x9F47B058362C84B5, "GET_ENTITY_MODEL"),
    (0x7239B21A38F536BA, "DOES_ENTITY_EXIST"),
    (0x5F9532F3B5CC2551, "IS_ENTITY_DEAD"),
    (0xB980061DA992779D, "IS_PED_HUMAN"),
    (0xFC8202EFC642E6F2, "GET_FRAME_COUNT"),
    (0xD3C2E180A40F031E, "IS_CUTSCENE_PLAYING"),
    (0xC7272775B4DC786E, "STOP_CUTSCENE"),
    (0xD220BDD222AC4A1E, "STOP_CUTSCENE_IMMEDIATELY"),
    (0xA33CDCCDA663159E, "GET_MISSION_FLAG"),
    (0x0A7B270912999B3C, "IS_ENTITY_A_MISSION_ENTITY"),
];

/// Handler addresses of [`USED`], by name.
pub struct Natives {
    by_name: HashMap<&'static str, usize>,
    /// Every mapped native but the `low` ones: hash -> handler RVA.
    pub rvas: HashMap<u64, usize>,
}

impl Natives {
    /// Reads the map; every used native must be there (any tier but `low`).
    pub fn load(file: &Path, base: usize) -> Result<(Self, Vec<String>), String> {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let mut map = HashMap::new();
        let mut rvas = HashMap::new();
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let mut p = line.split_whitespace();
            let (Some(h), Some(rva), Some(tier)) = (p.next(), p.next(), p.next()) else { continue };
            if let (Ok(h), Ok(rva)) = (u64::from_str_radix(h, 16), usize::from_str_radix(rva, 16)) {
                map.insert(h, (rva, tier.to_string()));
                if tier != "low" {
                    rvas.insert(h, rva);
                }
            }
        }
        let mut by_name = HashMap::new();
        let mut notes = Vec::new();
        for &(hash, name) in USED {
            let (rva, tier) = map.get(&hash).ok_or_else(|| format!("{name} ({hash:#018x}) is not in the map"))?;
            if tier == "low" {
                return Err(format!("{name} is only mapped with low confidence"));
            }
            notes.push(format!("{name} at +{rva:#x} ({tier})"));
            by_name.insert(name, base + rva);
        }
        Ok((Self { by_name, rvas }, notes))
    }

    pub fn addr(&self, name: &str) -> usize {
        self.by_name[name]
    }

    /// Calls a native with integer/handle arguments and returns its first 8 return bytes.
    ///
    /// # Safety
    /// On the game's script thread (inside a script's call of a native), with the arguments
    /// the native expects.
    pub unsafe fn call(&self, name: &str, args: &[u64]) -> u64 {
        call_at(self.addr(name), args)
    }
}

/// # Safety
/// As [`Natives::call`], with `handler` a native's handler.
pub unsafe fn call_at(handler: usize, args: &[u64]) -> u64 {
    let mut ret = [0u64; 4];
    let mut a = [0u64; 32];
    a[..args.len()].copy_from_slice(args);
    let mut ctx = Ctx { ret: ret.as_mut_ptr(), arg_count: args.len() as u32, _pad: 0, args: a.as_mut_ptr(), data_count: 0, _data: [0; 128] };
    let f: Handler = std::mem::transmute(handler);
    f(&mut ctx);
    ret[0]
}

/// The game's model hash of a name (Jenkins one-at-a-time over the lower-cased name).
pub fn joaat(name: &str) -> u32 {
    let mut h: u32 = 0;
    for b in name.bytes().map(|b| b.to_ascii_lowercase()) {
        h = h.wrapping_add(u32::from(b));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

#[cfg(test)]
mod tests {
    #[test]
    fn joaat() {
        // Known model hashes: Franklin, Michael, Trevor.
        assert_eq!(super::joaat("player_one"), 0x9B22DBAF);
        assert_eq!(super::joaat("player_zero"), 0x0D7114C9);
        assert_eq!(super::joaat("PLAYER_TWO"), 0x9B810FA2);
    }
}
