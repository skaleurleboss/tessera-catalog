//! The folders Tessera uses: `%TESSERA_HOME%`, or `%LOCALAPPDATA%\Tessera`.

use std::env;
use std::path::PathBuf;

pub fn data_dir() -> PathBuf {
    env::var_os("TESSERA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Tessera"))
}

pub fn mods_dir() -> PathBuf {
    data_dir().join("mods")
}

pub fn profiles_dir() -> PathBuf {
    data_dir().join("profiles")
}

/// Game libraries, from official presets: loaded when a mod needs one.
pub fn libraries_dir() -> PathBuf {
    data_dir().join(tessera_sdk::plan::LIBRARIES)
}

/// Official presets (`.tesa`), installed from the catalog or by hand.
pub fn presets_dir() -> PathBuf {
    data_dir().join("presets")
}

/// The app's settings (`key = value`), such as the catalog's address.
pub fn settings_file() -> PathBuf {
    data_dir().join("settings.txt")
}

/// The host's log, written by `tessera_host.dll` inside the game.
pub fn host_log() -> PathBuf {
    data_dir().join("bin").join("tessera.log")
}

/// Crash reports and minidumps the host writes when the game crashes.
pub fn crash_dir() -> PathBuf {
    data_dir().join("bin").join("crashes")
}

/// The newest crash report of `game` (its `game` line): its path and text.
pub fn latest_crash(game: &str) -> Option<(PathBuf, String)> {
    let mut reports: Vec<PathBuf> = std::fs::read_dir(crash_dir()).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "txt")).collect();
    // crash-<unix seconds>.txt: the name sorts by time once the numbers have the same length.
    reports.sort_by_key(|p| (p.file_name().map_or(0, |n| n.len()), p.file_name().map(|n| n.to_os_string())));
    reports.into_iter().rev().find_map(|path| {
        let text = std::fs::read_to_string(&path).ok()?;
        let of = text.lines().find_map(|l| l.strip_prefix("game")).map(str::trim)?;
        of.eq_ignore_ascii_case(game).then_some((path, text))
    })
}
