//! Which mods load, and in what order: what the host does before loading anything, and what
//! `tessera check` and the app show beforehand. Taken from the Minecraft and Unity loaders:
//!
//! - `requires` / `recommends` / `conflicts` / `breaks`, each with a version range (Fabric's
//!   `depends` / `recommends` / `conflicts` / `breaks`);
//! - `after` / `before` for mods that are there, without needing them (NeoForge's ordering);
//! - two copies of the same mod: the newest version loads (BepInEx);
//! - mods shipped inside another one, in its `bundled` folder (Fabric's jar-in-jar);
//! - a load-order cycle is reported and broken, never loaded blindly.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::{version, Manifest};

/// A mod folder found on disk.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub dir: PathBuf,
    /// The folder's name (for a bundled mod: `outer/bundled/inner`).
    pub folder: String,
    pub manifest: Manifest,
    /// The folder has no `manifest.txt`.
    pub no_manifest: bool,
}

/// The folder in a mod where the mods it ships with it are.
pub const BUNDLED: &str = "bundled";

/// The mod folders in `mods` that are on (a name starting with `_` or `.` is off), with the
/// mods bundled in them, by folder name.
pub fn candidates(mods: &Path) -> Vec<Candidate> {
    let mut out = Vec::new();
    collect(mods, "", &mut out, 0);
    out
}

/// The folder of game libraries, beside the mods folder (`<data>\libraries`): the optional
/// libraries official game presets bring (see `docs/libraries.md`).
pub const LIBRARIES: &str = "libraries";

/// The mods of `mods`, plus the libraries in `libraries` that one of them targeting `game`
/// needs (`requires`, `recommends`, and what those libraries need in turn). A library is never
/// loaded for nothing; a mod of the same id in the mods folder (a library's developer's own
/// build) wins over it.
pub fn with_libraries(mods: Vec<Candidate>, libraries: &Path, game: &str) -> Vec<Candidate> {
    let mut libs = Vec::new();
    collect(libraries, &format!("{LIBRARIES}/"), &mut libs, 1);
    add_libraries(mods, libs, game)
}

/// [`with_libraries`] on candidates already read.
pub fn add_libraries(mut mods: Vec<Candidate>, libs: Vec<Candidate>, game: &str) -> Vec<Candidate> {
    let wanted = |m: &Manifest| -> Vec<String> { m.requires.iter().chain(&m.recommends).map(|d| d.id.clone()).collect() };
    let mut queue: Vec<String> = mods
        .iter()
        .filter(|c| !c.no_manifest && crate::manifest_targets(&c.manifest.games, game))
        .flat_map(|c| wanted(&c.manifest))
        .collect();
    let mut libs: Vec<Option<Candidate>> = libs.into_iter().map(Some).collect();
    while let Some(id) = queue.pop() {
        if mods.iter().any(|c| c.manifest.id == id) {
            continue;
        }
        if let Some(lib) = libs.iter_mut().find(|l| l.as_ref().is_some_and(|l| l.manifest.id == id)).and_then(Option::take) {
            queue.extend(wanted(&lib.manifest));
            mods.push(lib);
        }
    }
    mods
}

fn collect(dir: &Path, prefix: &str, out: &mut Vec<Candidate>, depth: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut dirs: Vec<_> = entries.flatten().filter(|e| e.path().is_dir()).collect();
    dirs.sort_by_key(|e| e.file_name());
    for d in dirs {
        let name = d.file_name().to_string_lossy().into_owned();
        if name.starts_with('_') || name.starts_with('.') {
            continue;
        }
        let folder = format!("{prefix}{name}");
        let Ok(text) = std::fs::read_to_string(d.path().join("manifest.txt")) else {
            // Reported (a mod copied without its manifest), not silently passed over; a
            // bundled folder without one is not a mod.
            if depth == 0 {
                out.push(Candidate { dir: d.path(), folder, manifest: Manifest::default(), no_manifest: true });
            }
            continue;
        };
        out.push(Candidate { dir: d.path(), folder: folder.clone(), manifest: Manifest::parse(&text), no_manifest: false });
        // One level of bundling is enough; deeper would let a mod hide a chain.
        if depth == 0 {
            collect(&d.path().join(BUNDLED), &format!("{folder}/{BUNDLED}/"), out, depth + 1);
        }
    }
}

/// What will happen.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    /// To load, in this order.
    pub order: Vec<Candidate>,
    /// Not loaded: folder, why.
    pub skipped: Vec<(String, String)>,
    /// Loaded, but worth knowing.
    pub warnings: Vec<String>,
}

impl Plan {
    /// The plan for these mods in `game` at `game_version`, under a host of ABI `abi_minor`.
    pub fn new(candidates: Vec<Candidate>, game: &str, game_version: Option<&str>, abi_minor: u32) -> Self {
        let mut plan = Plan::default();
        // The mod itself: game, build, ABI, manifest errors.
        let mut kept: Vec<Candidate> = Vec::new();
        for c in candidates {
            if c.no_manifest {
                plan.skipped.push((c.folder, "no manifest.txt".into()));
                continue;
            }
            match c.manifest.refusal(game, game_version, abi_minor) {
                Some(why) => plan.skipped.push((c.folder, why)),
                None => {
                    for e in &c.manifest.setting_errors {
                        plan.warnings.push(format!("{}: {e} (left out of its settings)", c.folder));
                    }
                    kept.push(c)
                }
            }
        }
        // Same id twice: the newest version, the first folder on a tie.
        let mut unique: Vec<Candidate> = Vec::new();
        for c in kept {
            match unique.iter_mut().find(|u| u.manifest.id == c.manifest.id) {
                Some(u) if version::compare(&c.manifest.version, &u.manifest.version).is_gt() => {
                    let old = std::mem::replace(u, c);
                    plan.skipped.push((old.folder, format!("{} {} is also in {}, newer: that one loads", old.manifest.id, old.manifest.version, u.folder)));
                }
                Some(u) => plan.skipped.push((c.folder, format!("{} {} is also in {} ({}): that one loads", c.manifest.id, c.manifest.version, u.folder, u.manifest.version))),
                None => unique.push(c),
            }
        }
        // Requirements and breaks, until nothing more drops out (a mod gone can take others).
        loop {
            let mut drop: Option<(usize, String)> = None;
            'mods: for (i, c) in unique.iter().enumerate() {
                let m = &c.manifest;
                let find = |id: &str| unique.iter().find(|o| o.manifest.id == id);
                let why = |id: &str| m.reason(id).map(|r| format!(" ({r})")).unwrap_or_default();
                for d in &m.requires {
                    match find(&d.id) {
                        None => {
                            drop = Some((i, format!("needs {d}, which is not installed or not loaded{}", why(&d.id))));
                            break 'mods;
                        }
                        Some(o) if !d.accepts(&o.manifest.version) => {
                            drop = Some((i, format!("needs {d}, but {} {} is installed{}", d.id, o.manifest.version, why(&d.id))));
                            break 'mods;
                        }
                        _ => {}
                    }
                }
                for d in &m.breaks {
                    if let Some(o) = find(&d.id).filter(|o| d.accepts(&o.manifest.version)) {
                        drop = Some((i, format!("cannot run beside {} {} (breaks {d}){}", d.id, o.manifest.version, why(&d.id))));
                        break 'mods;
                    }
                }
            }
            match drop {
                Some((i, why)) => {
                    let c = unique.remove(i);
                    plan.skipped.push((c.folder, why));
                }
                None => break,
            }
        }
        for c in &unique {
            let m = &c.manifest;
            let find = |id: &str| unique.iter().find(|o| o.manifest.id == id);
            let why = |id: &str| m.reason(id).map(|r| format!(" ({r})")).unwrap_or_default();
            for d in &m.conflicts {
                if let Some(o) = find(&d.id).filter(|o| d.accepts(&o.manifest.version)) {
                    plan.warnings.push(format!("{} and {} {} are known to clash{}", m.id, d.id, o.manifest.version, why(&d.id)));
                }
            }
            for d in &m.recommends {
                match find(&d.id) {
                    None => plan.warnings.push(format!("{} works better with {d}, not installed{}", m.id, why(&d.id))),
                    Some(o) if !d.accepts(&o.manifest.version) => {
                        plan.warnings.push(format!("{} works better with {d}; {} is installed{}", m.id, o.manifest.version, why(&d.id)))
                    }
                    _ => {}
                }
            }
        }
        plan.order(unique);
        plan
    }

    /// Orders `mods`: each after what it requires and what `after`/`before` say, backends
    /// first, then by folder name. A cycle through `after`/`before` alone is broken by leaving
    /// those out (with a warning); one through `requires` leaves its mods unloaded.
    fn order(&mut self, mods: Vec<Candidate>) {
        let n = mods.len();
        let index = |id: &str| mods.iter().position(|c| c.manifest.id == id);
        // edges[a] contains b: a loads before b.
        let mut hard: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
        let mut soft: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
        for (i, c) in mods.iter().enumerate() {
            for d in &c.manifest.requires {
                if let Some(j) = index(&d.id) {
                    hard[j].insert(i);
                }
            }
            for a in &c.manifest.after {
                if let Some(j) = index(a) {
                    soft[j].insert(i);
                }
            }
            for b in &c.manifest.before {
                if let Some(j) = index(b) {
                    soft[i].insert(j);
                }
            }
        }
        // Backends first, with whatever they require (else a backend's library would wait for
        // every ordinary mod before it).
        let mut early: Vec<bool> = mods.iter().map(|c| c.manifest.is_backend()).collect();
        let mut grew = true;
        while grew {
            grew = false;
            for j in 0..n {
                if !early[j] && hard[j].iter().any(|&i| early[i]) {
                    early[j] = true;
                    grew = true;
                }
            }
        }
        let key = |i: usize| (!early[i], mods[i].folder.clone());
        let sort = |use_soft: bool| -> (Vec<usize>, Vec<usize>) {
            let edges: Vec<BTreeSet<usize>> = (0..n).map(|i| if use_soft { hard[i].union(&soft[i]).copied().collect() } else { hard[i].clone() }).collect();
            let mut incoming = vec![0usize; n];
            for e in &edges {
                for &j in e {
                    incoming[j] += 1;
                }
            }
            let mut ready: BTreeSet<((bool, String), usize)> = (0..n).filter(|&i| incoming[i] == 0).map(|i| (key(i), i)).collect();
            let mut out = Vec::new();
            while let Some(first) = ready.iter().next().cloned() {
                ready.remove(&first);
                let i = first.1;
                out.push(i);
                for &j in &edges[i] {
                    incoming[j] -= 1;
                    if incoming[j] == 0 {
                        ready.insert((key(j), j));
                    }
                }
            }
            let left = (0..n).filter(|i| !out.contains(i)).collect();
            (out, left)
        };
        let (mut order, left) = sort(true);
        if !left.is_empty() {
            let names = |l: &[usize]| l.iter().map(|&i| mods[i].manifest.id.clone()).collect::<Vec<_>>().join(", ");
            let (o, still) = sort(false);
            if still.is_empty() {
                self.warnings.push(format!("load-order cycle through after/before between {}: those orderings are left out", names(&left)));
                order = o;
            } else {
                for &i in &still {
                    self.skipped.push((mods[i].folder.clone(), format!("load-order cycle through requires between {}", names(&still))));
                }
                order = o;
            }
        }
        let mut slots: Vec<Option<Candidate>> = mods.into_iter().map(Some).collect();
        self.order = order.into_iter().filter_map(|i| slots[i].take()).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(folder: &str, manifest: &str) -> Candidate {
        Candidate { dir: PathBuf::from(folder), folder: folder.into(), manifest: Manifest::parse(&format!("entry = x.dll\ngames = g\n{manifest}")), no_manifest: false }
    }

    fn ids(p: &Plan) -> Vec<String> {
        p.order.iter().map(|c| c.manifest.id.clone()).collect()
    }

    #[test]
    fn libraries_load_only_when_needed() {
        let libs = || vec![c("libraries/lib-a", "id = lib-a\nkind = backend\nrequires = lib-b"), c("libraries/lib-b", "id = lib-b\nkind = backend"), c("libraries/lib-c", "id = lib-c")];
        // Nobody needs them: none loads.
        let all = add_libraries(vec![c("m", "id = m")], libs(), "g");
        assert_eq!(all.len(), 1);
        // A mod needs lib-a, which needs lib-b: both come, first.
        let all = add_libraries(vec![c("m", "id = m\nrequires = lib-a")], libs(), "g");
        assert_eq!(ids(&Plan::new(all, "g", None, 1)), ["lib-b", "lib-a", "m"]);
        // recommends brings it too; a mod of another game brings nothing.
        assert_eq!(add_libraries(vec![c("m", "id = m\nrecommends = lib-c")], libs(), "g").len(), 2);
        assert_eq!(add_libraries(vec![c("m", "id = m\nrequires = lib-a")], libs(), "other").len(), 1);
        // The developer's own copy in the mods folder wins.
        let all = add_libraries(vec![c("m", "id = m\nrequires = lib-b"), c("lib-b", "id = lib-b\nkind = backend")], libs(), "g");
        assert_eq!(all.iter().filter(|c| c.manifest.id == "lib-b").map(|c| c.folder.as_str()).collect::<Vec<_>>(), ["lib-b"]);
    }

    #[test]
    fn requirements_and_versions() {
        let p = Plan::new(
            vec![
                c("a", "id = a\nrequires = lib >=2"),
                c("b", "id = b\nrequires = lib ^1"),
                c("c", "id = c\nrequires = b"),
                c("lib", "id = lib\nversion = 2.1"),
                c("d", "id = d\nrequires = ghost\nreason.ghost = the camera hooks"),
            ],
            "g",
            None,
            1,
        );
        assert_eq!(ids(&p), ["lib", "a"]);
        let why = |f: &str| p.skipped.iter().find(|(x, _)| x == f).map(|(_, w)| w.clone()).unwrap();
        assert!(why("b").contains("lib 2.1 is installed"));
        assert!(why("c").contains("needs b"));
        assert!(why("d").contains("the camera hooks"));
    }

    #[test]
    fn breaks_conflicts_recommends() {
        let p = Plan::new(
            vec![
                c("new", "id = new\nbreaks = old <2\nconflicts = hud\nrecommends = cam >=3"),
                c("old", "id = old\nversion = 1.5"),
                c("hud", "id = hud"),
                c("cam", "id = cam\nversion = 2"),
            ],
            "g",
            None,
            1,
        );
        assert_eq!(ids(&p), ["cam", "hud", "old"]);
        assert!(p.skipped[0].1.contains("cannot run beside old 1.5"));
        // `new` is gone, so its conflicts and recommendations do not apply.
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
        let p = Plan::new(vec![c("new", "id = new\nconflicts = hud\nrecommends = cam >=3"), c("hud", "id = hud"), c("cam", "id = cam\nversion = 2")], "g", None, 1);
        assert_eq!(p.warnings.len(), 2, "{:?}", p.warnings);
    }

    #[test]
    fn newest_copy_wins() {
        let p = Plan::new(vec![c("a1", "id = a\nversion = 1.9"), c("a2", "id = a\nversion = 1.10"), c("a3", "id = a\nversion = 1.10")], "g", None, 1);
        assert_eq!(p.order.len(), 1);
        assert_eq!(p.order[0].folder, "a2");
        assert_eq!(p.skipped.len(), 2);
    }

    #[test]
    fn ordering() {
        let p = Plan::new(
            vec![
                c("1-ui", "id = ui\nafter = zz"),
                c("2-x", "id = x\nbefore = ui"),
                c("3-backend", "id = be\nkind = backend\nrequires = core"),
                c("4-core", "id = core"),
                c("zz", "id = zz\nafter = ghost"),
            ],
            "g",
            None,
            1,
        );
        assert_eq!(ids(&p), ["core", "be", "x", "zz", "ui"]);
    }

    #[test]
    fn cycles() {
        let p = Plan::new(vec![c("a", "id = a\nafter = b"), c("b", "id = b\nafter = a")], "g", None, 1);
        assert_eq!(ids(&p), ["a", "b"]);
        assert!(p.warnings[0].contains("cycle"));
        let p = Plan::new(vec![c("a", "id = a\nrequires = b"), c("b", "id = b\nrequires = a"), c("c", "id = c")], "g", None, 1);
        assert_eq!(ids(&p), ["c"]);
        assert_eq!(p.skipped.len(), 2);
    }

    #[test]
    fn bad_ranges_and_bundles() {
        let p = Plan::new(vec![c("a", "id = a\nrequires = b >=1.x")], "g", None, 1);
        assert!(p.order.is_empty() && p.skipped[0].1.contains("manifest.txt"));

        let root = std::env::temp_dir().join(format!("tessera-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let w = |p: &Path, t: &str| {
            std::fs::create_dir_all(p).unwrap();
            std::fs::write(p.join("manifest.txt"), t).unwrap();
        };
        w(&root.join("big"), "id = big\nentry = b.dll\ngames = g\nrequires = lib");
        w(&root.join("big").join(BUNDLED).join("lib"), "id = lib\nversion = 1\nentry = l.dll\ngames = g");
        w(&root.join("lib"), "id = lib\nversion = 2\nentry = l.dll\ngames = g");
        w(&root.join("_off"), "id = off\nentry = o.dll\ngames = g");
        std::fs::create_dir_all(root.join("bare")).unwrap();
        let found = candidates(&root);
        assert_eq!(found.iter().map(|c| c.folder.as_str()).collect::<Vec<_>>(), ["bare", "big", "big/bundled/lib", "lib"]);
        let p = Plan::new(found, "g", None, 1);
        assert_eq!(p.order.iter().map(|c| c.folder.as_str()).collect::<Vec<_>>(), ["lib", "big"]);
        assert!(p.skipped.iter().any(|(f, w)| f == "bare" && w.contains("no manifest.txt")));
        let _ = std::fs::remove_dir_all(&root);
    }
}
