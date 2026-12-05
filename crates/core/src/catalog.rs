//! The online catalog of official presets: an `index.json` and the `.tesa` files beside it,
//! on a static site (GitHub Pages). The index is only a list: every file it names is checked
//! against the SHA-256 it gives, then must be signed by an official key to be installed.

use serde::{Deserialize, Serialize};

/// `index.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Index {
    /// The index format; this Tessera reads format 1.
    pub format: u32,
    pub presets: Vec<Entry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub version: u64,
    /// The `.tesa` file's name, beside `index.json`.
    pub file: String,
    pub sha256: String,
    /// The library the preset brings for mod makers (`<id> <version>`), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
}

pub const INDEX: &str = "index.json";
const MAX_INDEX: usize = 1 << 20;

pub fn parse(bytes: &[u8]) -> Result<Index, String> {
    if bytes.len() > MAX_INDEX {
        return Err("index.json trop gros".into());
    }
    let index: Index = serde_json::from_slice(bytes).map_err(|e| format!("index.json illisible : {e}"))?;
    if index.format != 1 {
        return Err(format!("index.json au format {}, cette version de Tessera lit le format 1", index.format));
    }
    if let Some(e) = index.presets.iter().find(|e| !is_plain_file(&e.file)) {
        return Err(format!("index.json : nom de fichier refusé : {:?}", e.file));
    }
    Ok(index)
}

/// `name.tesa`, nothing that could point elsewhere on the site or on disk.
fn is_plain_file(name: &str) -> bool {
    name.ends_with(&format!(".{}", crate::preset::EXTENSION))
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !name.contains("..")
}

/// The address of a file of the catalog whose `index.json` is at `base` (with or without
/// `index.json` and the last `/`). Only `https://` addresses are used.
pub fn url(base: &str, file: &str) -> Result<String, String> {
    let base = base.trim().trim_end_matches(INDEX).trim_end_matches('/');
    if !base.starts_with("https://") {
        return Err("l'adresse du catalogue doit commencer par https://".into());
    }
    Ok(format!("{base}/{file}"))
}

/// Checks a downloaded file against its entry.
pub fn check(entry: &Entry, bytes: &[u8]) -> Result<(), String> {
    let got = crate::preset::sha256_hex(bytes);
    if !got.eq_ignore_ascii_case(&entry.sha256) {
        return Err(format!("{} : le fichier téléchargé ne correspond pas à l'index (SHA-256 {got})", entry.file));
    }
    Ok(())
}

/// Builds `index.json` from the `.tesa` files of `dir`: each must be official.
pub fn build(dir: &std::path::Path, keys: &[ed25519_dalek::VerifyingKey]) -> Result<Index, String> {
    let mut presets = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("{} : {e}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == crate::preset::EXTENSION))
        .collect();
    files.sort();
    for f in files {
        let bytes = std::fs::read(&f).map_err(|e| format!("{} : {e}", f.display()))?;
        let p = crate::preset::read(&bytes, keys).map_err(|e| format!("{} : {e}", f.display()))?;
        if p.verdict != crate::preset::Verdict::Official {
            return Err(format!("{} n'est pas officiel ({:?}) : le catalogue n'en contient que d'officiels", f.display(), p.verdict));
        }
        let file = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if !is_plain_file(&file) {
            return Err(format!("{file} : renommez-le avec seulement lettres, chiffres, - _ ."));
        }
        let library = p.library()?.map(|l| format!("{} {}", l.id, l.version));
        presets.push(Entry { id: p.id, name: p.name, version: p.version, file, sha256: crate::preset::sha256_hex(&bytes), library });
    }
    Ok(Index { format: 1, presets })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_is_checked() {
        let ok = br#"{"format":1,"presets":[{"id":"cs","name":"CS","version":2,"file":"cs.tesa","sha256":"00"}]}"#;
        assert_eq!(parse(ok).unwrap().presets[0].id, "cs");
        assert!(parse(br#"{"format":2,"presets":[]}"#).is_err());
        for bad in ["../x.tesa", "x.exe", "https://evil/x.tesa", "a/b.tesa"] {
            let j = format!(r#"{{"format":1,"presets":[{{"id":"x","name":"x","version":1,"file":"{bad}","sha256":"00"}}]}}"#);
            assert!(parse(j.as_bytes()).is_err(), "{bad}");
        }
        assert_eq!(url("https://me.github.io/presets/index.json", "cs.tesa").unwrap(), "https://me.github.io/presets/cs.tesa");
        assert_eq!(url("https://me.github.io/presets/", "cs.tesa").unwrap(), "https://me.github.io/presets/cs.tesa");
        assert!(url("http://me.github.io/presets", "cs.tesa").is_err());
        let e = Entry { id: "x".into(), name: "x".into(), version: 1, file: "x.tesa".into(), sha256: crate::preset::sha256_hex(b"abc"), library: None };
        assert!(check(&e, b"abc").is_ok() && check(&e, b"abd").is_err());
    }

    /// The whole way of an official preset: signed, listed by `build`, the index read back,
    /// the file checked against it, installed, then loaded as official. A file swapped on the
    /// site after the index was written fails the check.
    #[test]
    fn from_the_catalog_to_the_profiles() {
        use std::collections::BTreeMap;
        let base = std::env::temp_dir().join(format!("tessera-catalog-test-{}", std::process::id()));
        let (site, presets, mine) = (base.join("site"), base.join("presets"), base.join("profiles"));
        std::fs::create_dir_all(&site).unwrap();
        let key = crate::preset::new_key();
        let keys = [key.verifying_key()];
        let files = BTreeMap::from([("preset.txt".to_string(), b"id = cs2
name = Counter-Strike 2
version = 3
exe = cs2.exe
".to_vec())]);
        let signed = crate::preset::write(&files, Some(&key)).unwrap();
        std::fs::write(site.join("cs2.tesa"), &signed).unwrap();

        let json = serde_json::to_vec(&build(&site, &keys).unwrap()).unwrap();
        let index = parse(&json).unwrap();
        let entry = &index.presets[0];
        assert_eq!((entry.id.as_str(), entry.version, entry.file.as_str()), ("cs2", 3, "cs2.tesa"));
        assert_eq!(url("https://me.github.io/tessera/", &entry.file).unwrap(), "https://me.github.io/tessera/cs2.tesa");

        let downloaded = std::fs::read(site.join(&entry.file)).unwrap();
        check(entry, &downloaded).unwrap();
        let (none, _) = crate::profiles::all_from(&mine, &presets, &keys);
        crate::install::install(&downloaded, &keys, &none, &presets, &mine, &base.join("libraries"), false).unwrap();
        let (all, warnings) = crate::profiles::all_from(&mine, &presets, &keys);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(all.iter().any(|p| p.id == "cs2" && p.official && p.name == "Counter-Strike 2"));

        // Swapped on the site: the index no longer matches.
        let other = crate::preset::write(&files, Some(&crate::preset::new_key())).unwrap();
        assert!(check(entry, &other).is_err());
        // And an unofficial file in the site's folder stops the index from being written.
        std::fs::write(site.join("fake.tesa"), &other).unwrap();
        assert!(build(&site, &keys).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }
}
