//! Game profiles, as data: `profiles/*.txt` built in; official presets
//! (`.tesa`, signed) in `%LOCALAPPDATA%\Tessera\presets\`; the user's own in
//! `%LOCALAPPDATA%\Tessera\profiles\*.txt`. Same `key = value` format as a mod's manifest.

use std::fs;
use std::path::Path;

use tessera_sdk::{list, parse_manifest};

const BUILT_IN: &[&str] = &[
    include_str!("../../../profiles/gta5-enhanced.txt"),
    include_str!("../../../profiles/gta5.txt"),
    include_str!("../../../profiles/gta6.txt"),
];

/// Seconds `run` waits after the game's process appears when the profile says nothing.
pub const DEFAULT_DELAY: u64 = 5;

#[derive(Debug, Clone)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// What to know about the game, shown on its page (not used by Tessera otherwise).
    pub notes: String,
    /// `supported`, or `planned` (known by name, refused until complete).
    pub status: String,
    pub exe: String,
    /// Anti-cheat processes: while one runs, nothing is injected, and the host closes the
    /// game if one starts after.
    pub blockers: Vec<String>,
    /// Where the game is usually installed, for `tessera launch` (else `--dir`).
    pub install_dirs: Vec<String>,
    /// What starts the game there, and its arguments (the publisher's own single-player switch).
    pub starter: String,
    pub starter_args: Vec<String>,
    /// The Authenticode publisher the executable must be signed by; empty = not checked.
    pub signer: String,
    /// Accepted executable file versions; empty = not checked (a `planned` profile refuses).
    pub builds: Vec<String>,
    /// When the game is ready for its mods (`ready = graphics | window | none`).
    pub ready: crate::process::Ready,
    /// Seconds to wait at least after the game's process appears (`delay`, 5 by default).
    pub delay: u64,
    /// `launch = suspended`: `tessera launch` starts the executable itself, paused, loads the
    /// mods before the game's first line of code, then lets it go (SKSE, Reloaded-II). Only
    /// for a game whose executable can be started directly.
    pub suspended: bool,
    /// `load_at = <dll>!<function>`: the mods load at the game's first call to that import.
    pub load_at: String,
    /// What is not known yet, for a planned profile.
    pub missing: Vec<String>,
    pub built_in: bool,
    /// From a `.tesa` preset signed by an official key.
    pub official: bool,
}

impl Profile {
    pub fn parse(text: &str, built_in: bool) -> Result<Self, String> {
        let m = parse_manifest(text);
        let get = |k: &str| m.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone()).unwrap_or_default();
        let all = |k: &str| m.iter().filter(|(key, _)| key == k).map(|(_, v)| v.clone()).filter(|v| !v.is_empty()).collect();
        let p = Self {
            id: get("id"),
            name: get("name"),
            notes: get("notes"),
            status: Some(get("status")).filter(|s| !s.is_empty()).unwrap_or_else(|| "supported".into()),
            exe: get("exe"),
            blockers: list(&get("block")),
            install_dirs: all("install"),
            starter: get("starter"),
            starter_args: get("starter_args").split_whitespace().map(str::to_string).collect(),
            signer: get("signer"),
            builds: list(&get("builds")),
            ready: crate::process::Ready::parse(&get("ready")).map_err(|e| format!("profile {}: {e}", get("id")))?,
            delay: match get("delay").trim() {
                "" => DEFAULT_DELAY,
                d => d.parse().ok().filter(|&s| s <= 600).ok_or_else(|| format!("profile {}: delay must be a number of seconds, 0 to 600", get("id")))?,
            },
            suspended: match get("launch").trim() {
                "" | "normal" => false,
                "suspended" => true,
                other => return Err(format!("profile {}: launch = {other:?}: normal or suspended", get("id"))),
            },
            load_at: get("load_at"),
            missing: list(&get("missing")),
            built_in,
            official: false,
        };
        if p.id.is_empty() {
            return Err("profile without id".into());
        }
        if p.status != "supported" && p.status != "planned" {
            return Err(format!("profile {}: status must be supported or planned", p.id));
        }
        if p.status == "supported" && p.exe.is_empty() {
            return Err(format!("profile {}: supported but no exe", p.id));
        }
        if !p.load_at.is_empty() && p.load_at.split_once('!').is_none_or(|(d, f)| d.trim().is_empty() || f.trim().is_empty()) {
            return Err(format!("profile {}: load_at must be <dll>!<function>, such as kernel32.dll!GetSystemTimeAsFileTime", p.id));
        }
        if !built_in {
            // A profile from outside (the user's, or a downloaded preset) names programs, it
            // does not hold paths: `launch` starts `starter` from the install folder only.
            for (what, name) in [("exe", &p.exe), ("starter", &p.starter)] {
                if !name.is_empty() && !is_bare_exe(name) {
                    return Err(format!("profile {}: {what} must be a file name ending in .exe, without a folder", p.id));
                }
            }
            if let Some(d) = p.install_dirs.iter().find(|d| !Path::new(d).is_absolute() || d.contains("..")) {
                return Err(format!("profile {}: install must be a full folder path: {d}", p.id));
            }
        }
        Ok(p)
    }

    /// Why this profile cannot be used to load mods now, if it cannot.
    pub fn not_ready(&self) -> Option<String> {
        if self.status == "planned" {
            let missing = if self.missing.is_empty() { "see its profile".to_string() } else { self.missing.join(", ") };
            return Some(format!("{} ({}) is planned, not supported yet: not known yet: {missing}", self.id, self.name));
        }
        None
    }
}

/// `Game.exe`: a file name, no folder, no `..`, ending in `.exe`.
pub fn is_bare_exe(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".exe") && !name.contains(['\\', '/', ':']) && !name.contains("..") && name.trim() == name
}

impl Profile {
    /// Whether the profile has gates (planned, signer, builds) that `--exe` must not step around.
    pub fn gated(&self) -> bool {
        self.not_ready().is_some() || !self.signer.is_empty() || !self.builds.is_empty()
    }
}

/// For `run --exe`: the gated profile a running executable belongs to, recognised by its
/// Authenticode signer (`signer`, empty when not validly signed), since a planned profile's
/// executable name is not known. An executable named as an ungated profile's (GTA5.exe) is
/// left to that profile, so a game of the same publisher without gates works as before.
pub fn gated_by_signer<'a>(all: &'a [Profile], exe_name: &str, signer: &str) -> Option<&'a Profile> {
    if signer.is_empty() || all.iter().any(|p| !p.gated() && !p.exe.is_empty() && p.exe.eq_ignore_ascii_case(exe_name)) {
        return None;
    }
    all.iter().find(|p| p.gated() && p.signer == signer)
}

/// Every profile: the built-in ones, then the official presets (in the `presets` folder
/// beside `user_dir`), then the user's. A later one may not reuse an earlier one's id, so
/// neither a preset nor the user can replace a built-in profile, nor the user an official one.
pub fn all(user_dir: &Path) -> (Vec<Profile>, Vec<String>) {
    all_from(user_dir, &user_dir.with_file_name("presets"), &crate::preset::official_keys())
}

pub fn all_from(user_dir: &Path, presets_dir: &Path, keys: &[ed25519_dalek::VerifyingKey]) -> (Vec<Profile>, Vec<String>) {
    let mut out: Vec<Profile> = BUILT_IN.iter().map(|t| Profile::parse(t, true).expect("built-in profile")).collect();
    let mut warnings = Vec::new();
    let mut add = |out: &mut Vec<Profile>, f: &Path, parsed: Result<Profile, String>| match parsed {
        Ok(p) if out.iter().any(|o| o.id.eq_ignore_ascii_case(&p.id)) => {
            warnings.push(format!("{}: id {} is already a profile; ignored", f.display(), p.id))
        }
        Ok(p) => out.push(p),
        Err(e) => warnings.push(format!("{}: {e}", f.display())),
    };
    for f in files_with(presets_dir, crate::preset::EXTENSION) {
        let parsed = fs::read(&f).map_err(|e| e.to_string()).and_then(|b| crate::preset::read(&b, keys)).and_then(|preset| {
            if preset.verdict != crate::preset::Verdict::Official {
                return Err(format!("not an official preset ({:?}); ignored", preset.verdict));
            }
            let mut p = Profile::parse(&preset.text(), false)?;
            p.official = true;
            Ok(p)
        });
        add(&mut out, &f, parsed);
    }
    for f in files_with(user_dir, "txt") {
        let parsed = fs::read_to_string(&f).map_err(|e| e.to_string()).and_then(|t| Profile::parse(&t, false));
        add(&mut out, &f, parsed);
    }
    (out, warnings)
}

fn files_with(dir: &Path, ext: &str) -> Vec<std::path::PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<_> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))).collect();
    files.sort();
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_profiles() {
        let (all, _) = all(Path::new(r"C:\no\such\dir"));
        let v = all.iter().find(|p| p.id == "gta5-enhanced").unwrap();
        // The same as the profile tessera had in code before profiles were files.
        assert_eq!(v.exe, "GTA5_Enhanced.exe");
        assert_eq!(v.blockers, ["BEService.exe", "BEService_x64.exe", "GTA5_Enhanced_BE.exe"]);
        assert_eq!(v.install_dirs.len(), 2);
        assert_eq!(v.starter, "PlayGTAV.exe");
        assert_eq!(v.starter_args, ["-nobattleye"]);
        assert!(v.signer.is_empty() && v.builds.is_empty() && v.not_ready().is_none());
        let six = all.iter().find(|p| p.id == "gta6").unwrap();
        assert!(six.not_ready().is_some());
        assert!(six.exe.is_empty() && six.builds.is_empty());
    }

    #[test]
    fn exe_signed_like_a_gated_profile() {
        let (all, _) = all(Path::new(r"C:\no\such\dir"));
        let r = "Rockstar Games, Inc.";
        // An unknown executable signed by gta6's expected publisher: gta6's gates apply.
        assert_eq!(gated_by_signer(&all, "Unknown.exe", r).map(|p| p.id.as_str()), Some("gta6"));
        // GTA V's own executables (ungated profiles) work with --exe as before.
        assert!(gated_by_signer(&all, "GTA5.exe", r).is_none());
        assert!(gated_by_signer(&all, "gta5_enhanced.EXE", r).is_none());
        // Other publishers, and unsigned files, are not any profile's.
        assert!(gated_by_signer(&all, "Unknown.exe", "Someone Else").is_none());
        assert!(gated_by_signer(&all, "Unknown.exe", "").is_none());
    }

    #[test]
    fn outside_profiles_name_programs_not_paths() {
        assert!(Profile::parse("id = a\nexe = A.exe\nstarter = Start.exe\ninstall = C:\\Games\\A", false).is_ok());
        for bad in [
            "id = a\nexe = A.exe\nstarter = C:\\Windows\\System32\\cmd.exe",
            "id = a\nexe = A.exe\nstarter = ..\\x.exe",
            "id = a\nexe = A.exe\nstarter = run.bat",
            "id = a\nexe = sub/A.exe",
            "id = a\nexe = A.exe\ninstall = Games\\A",
        ] {
            assert!(Profile::parse(bad, false).is_err(), "{bad}");
        }
    }

    #[test]
    fn official_presets_load_between_built_ins_and_the_users() {
        use crate::preset;
        use std::collections::BTreeMap;
        let base = std::env::temp_dir().join(format!("tessera-presets-test-{}", std::process::id()));
        let (users, presets) = (base.join("profiles"), base.join("presets"));
        fs::create_dir_all(&users).unwrap();
        fs::create_dir_all(&presets).unwrap();
        let key = preset::new_key();
        let pack = |text: &str, signed: bool| {
            let files = BTreeMap::from([("preset.txt".to_string(), text.as_bytes().to_vec())]);
            preset::write(&files, signed.then_some(&key)).unwrap()
        };
        fs::write(presets.join("cs.tesa"), pack("id = cs\nexe = cs.exe", true)).unwrap();
        fs::write(presets.join("fake.tesa"), pack("id = fake\nexe = f.exe", false)).unwrap();
        fs::write(presets.join("gta.tesa"), pack("id = gta5\nexe = x.exe", true)).unwrap();
        fs::write(users.join("cs.txt"), "id = cs\nexe = mine.exe").unwrap();
        let (all, warnings) = all_from(&users, &presets, &[key.verifying_key()]);
        let _ = fs::remove_dir_all(&base);
        let cs = all.iter().find(|p| p.id == "cs").unwrap();
        assert!(cs.official && cs.exe == "cs.exe", "the official preset wins over the user's");
        assert!(all.iter().all(|p| p.id != "fake"), "unsigned presets are not loaded as official");
        assert_eq!(all.iter().find(|p| p.id == "gta5").unwrap().exe, "GTA5.exe", "a preset cannot replace a built-in");
        assert_eq!(warnings.len(), 3, "{warnings:?}");
    }

    #[test]
    fn user_profiles_cannot_replace_built_ins() {
        let dir = std::env::temp_dir().join(format!("tessera-profiles-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.txt"), "id = gta6\nstatus = supported\nexe = x.exe").unwrap();
        fs::write(dir.join("b.txt"), "id = mygame\nexe = My.exe\nblock = AC.exe").unwrap();
        let (all, warnings) = all(&dir);
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(warnings.len(), 1);
        assert!(all.iter().find(|p| p.id == "gta6").unwrap().not_ready().is_some());
        assert_eq!(all.iter().find(|p| p.id == "mygame").unwrap().blockers, ["AC.exe"]);
    }
}
