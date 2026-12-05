//! `tessera doc [<topic>]`: the guides, built into tessera.exe, so whoever has only the exe
//! has them too. The same files as `docs/` in the repository.

/// Each topic: its name, other names it answers to, one line on it, the text.
const TOPICS: &[(&str, &[&str], &str, &str)] = &[
    ("premier-mod", &["mod", "start", "debut"], "votre premier mod en 5 minutes", include_str!("../../../docs/premier-mod.md")),
    ("langages", &["lua", "wasm", "webassembly", "c", "rust", "languages"], "Lua, WebAssembly, Rust, C : écrire un mod et appeler les librairies", include_str!("../../../docs/langages.md")),
    ("librairie", &["creer-librairie", "library", "lib", "libs"], "créer une librairie pour les autres mods", include_str!("../../../docs/creer-une-librairie.md")),
    ("librairies-officielles", &["gta5", "cs2", "officielles"], "les librairies de GTA V et CS2, et comment elles arrivent", include_str!("../../../docs/libraries.md")),
    ("manifest", &["manifest.txt", "reglages", "settings"], "manifest.txt : identité, dépendances, réglages", include_str!("../../../docs/manifest.md")),
    ("presets", &["tesa", "preset"], "les presets .tesa : régler un jeu, les partager", include_str!("../../../docs/presets.md")),
];

/// The text for a terminal: the markdown as it is, without the code fences' lines.
fn plain(md: &str) -> String {
    md.lines().filter(|l| !l.trim_start().starts_with("```")).collect::<Vec<_>>().join("\n")
}

fn find(name: &str) -> Option<&'static (&'static str, &'static [&'static str], &'static str, &'static str)> {
    let n = name.to_ascii_lowercase();
    TOPICS.iter().find(|t| t.0 == n || t.1.contains(&n.as_str()))
}

pub fn command(args: &[String]) -> Result<(), String> {
    match args.first() {
        None => {
            println!("tessera doc <sujet> :\n");
            for (name, _, line, _) in TOPICS {
                println!("  {name:<24} {line}");
            }
            println!("\nAussi : tessera <commande> --help, tessera libs (les librairies et leurs fonctions).");
            Ok(())
        }
        Some(name) => {
            let t = find(name).ok_or_else(|| format!("pas de sujet {name} : {}", TOPICS.iter().map(|t| t.0).collect::<Vec<_>>().join(", ")))?;
            println!("{}", plain(t.3));
            Ok(())
        }
    }
}

/// The topic that goes with a command, for its `--help`.
pub fn topic_for(command: &str) -> Option<&'static str> {
    Some(match command {
        "new" | "dev" | "log" | "send" | "load" => "premier-mod",
        "libs" => "librairie",
        "check" | "plan" | "install" | "list" => "manifest",
        "preset" => "presets",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_topic_is_found_by_its_names() {
        for (name, others, _, text) in TOPICS {
            assert!(find(name).is_some());
            assert!(text.len() > 200, "{name} looks empty");
            for o in *others {
                assert_eq!(find(o).map(|t| t.0), Some(*name), "{o}");
            }
        }
        assert!(find("LUA").is_some());
        assert!(!plain("a\n```lua\nb\n```").contains("```"));
    }
}
