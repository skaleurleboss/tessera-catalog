//! What Tessera's proxy `version.dll` in a game's folder looks like from outside: shared by
//! `tessera proxy` (which installs and removes it) and the app (which shows it).

use std::fs;
use std::path::Path;

/// The name the proxy takes in the game's folder.
pub const DLL: &str = "version.dll";
/// Its settings, beside it.
pub const SETTINGS: &str = "tessera-proxy.txt";

/// Whether the DLL at `path` is Tessera's proxy (it exports `tessera_proxy`), read from the file.
pub fn is_ours(path: &Path) -> bool {
    let Ok(bytes) = fs::read(path) else { return false };
    bytes.windows(b"tessera_proxy\0".len()).any(|w| w == b"tessera_proxy\0")
}

/// The proxy in a game's folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// No version.dll: the mods load only through tessera run/launch.
    Absent,
    /// Tessera's, loading the mods at every start (or turned off with `off = 1`).
    Ours { off: bool },
    /// A version.dll of another program (another mod loader?).
    Foreign,
}

pub fn state(game_dir: &Path) -> State {
    let dll = game_dir.join(DLL);
    if !dll.exists() {
        return State::Absent;
    }
    if !is_ours(&dll) {
        return State::Foreign;
    }
    let off = fs::read_to_string(game_dir.join(SETTINGS)).unwrap_or_default().lines().any(|l| l.replace(' ', "") == "off=1");
    State::Ours { off }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states() {
        let dir = std::env::temp_dir().join(format!("tessera-proxy-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(state(&dir), State::Absent);
        fs::write(dir.join(DLL), b"MZ...other").unwrap();
        assert_eq!(state(&dir), State::Foreign);
        fs::write(dir.join(DLL), b"MZ...tessera_proxy\0...").unwrap();
        assert_eq!(state(&dir), State::Ours { off: false });
        fs::write(dir.join(SETTINGS), "off = 1\n").unwrap();
        assert_eq!(state(&dir), State::Ours { off: true });
        let _ = fs::remove_dir_all(&dir);
    }
}
