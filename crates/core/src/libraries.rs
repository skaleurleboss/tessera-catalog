//! The libraries mods can use, found on disk: the games' libraries from official presets and
//! the runtimes (in `libraries`), your own (a backend with a `describe.txt` in the mods
//! folder, which wins over one of the same id). What `tessera libs` lists and what the
//! Atelier shows Claude.

use std::fs;
use std::path::{Path, PathBuf};

use tessera_sdk::Manifest;

/// A library found on disk.
pub struct Found {
    pub manifest: Manifest,
    pub dir: PathBuf,
    /// Where it is: "official", "runtime", "yours".
    pub from: &'static str,
}

impl Found {
    /// Its `describe.txt`: one function per line.
    pub fn describe(&self) -> Option<String> {
        fs::read_to_string(self.dir.join("describe.txt")).ok()
    }
}

fn read_dir(dir: &Path, only_backends: bool, from: &'static str) -> Vec<Found> {
    let mut out: Vec<Found> = fs::read_dir(dir)
        .map(|r| {
            r.flatten()
                .filter(|e| !e.file_name().to_string_lossy().starts_with('_'))
                .filter_map(|e| {
                    let m = Manifest::parse(&fs::read_to_string(e.path().join("manifest.txt")).ok()?);
                    (!m.id.is_empty() && (!only_backends || (m.is_backend() && e.path().join("describe.txt").is_file()))).then(|| Found { manifest: m, dir: e.path(), from })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    out
}

/// Every library in `libraries` and `mods`, sorted by id within each.
pub fn all(libraries: &Path, mods: &Path) -> Vec<Found> {
    let runtimes: Vec<&str> = crate::runtimes::RUNTIMES.iter().map(|r| r.0).collect();
    let mut found: Vec<Found> = read_dir(libraries, false, "official")
        .into_iter()
        .map(|mut f| {
            if runtimes.contains(&f.manifest.id.as_str()) {
                f.from = "runtime";
            }
            f
        })
        .collect();
    for f in read_dir(mods, true, "yours") {
        found.retain(|x| x.manifest.id != f.manifest.id);
        found.push(f);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yours_wins_over_the_official_one() {
        let root = std::env::temp_dir().join(format!("tessera-libraries-{}", std::process::id()));
        let (libs, mods) = (root.join("libraries"), root.join("mods"));
        for (dir, kind) in [(libs.join("a-lib"), "backend"), (libs.join("lua-lib"), "backend"), (mods.join("a-lib"), "backend"), (mods.join("plain"), "mod"), (mods.join("_off-lib"), "backend")] {
            fs::create_dir_all(&dir).unwrap();
            let id = dir.file_name().unwrap().to_string_lossy().trim_start_matches('_').to_string();
            fs::write(dir.join("manifest.txt"), format!("id = {id}\nversion = 1.0.0\nkind = {kind}\ngames = *\nentry = x.dll\n")).unwrap();
            fs::write(dir.join("describe.txt"), "f() -> nil : x\n").unwrap();
        }
        let found = all(&libs, &mods);
        let ids: Vec<(&str, &str)> = found.iter().map(|f| (f.manifest.id.as_str(), f.from)).collect();
        assert_eq!(ids, [("lua-lib", "runtime"), ("a-lib", "yours")]);
        assert!(found[1].describe().unwrap().starts_with("f()"));
        let _ = fs::remove_dir_all(&root);
    }
}
