# Librairies de jeu (support officiel)

Un preset officiel `.tesa` peut apporter, en plus du réglage du jeu, une **librairie** : un
mod qui donne aux autres mods ce que tout mod de ce jeu refait sinon de son côté. Elle est
facultative à deux titres :

- un preset n'est pas obligé d'en avoir une ;
- installée, elle ne se charge que si un mod activé la demande (`requires = <id>` ou
  `recommends = <id>` dans son `manifest.txt`). Sans mod qui la demande, rien ne change.

## Dans le `.tesa`

Un dossier `library/` : son `manifest.txt` (un mod de `kind = backend`, `games` = l'id du
preset), son DLL, ses fichiers de données, et `dev/` : ce dont un mod a besoin pour s'en
servir (un fichier Rust, un en-tête C). La signature couvre tout. Règles :

- noms simples, 4 niveaux au plus, extensions txt, dll, h, rs, md, json, png, toml ;
- 8 Mio au plus pour un DLL, 1 Mio pour les autres fichiers, 16 Mio l'archive ;
- **la librairie n'est installée que depuis un preset officiel** (c'est du code qui tourne
  dans le jeu) : un preset non signé qui en apporte une est refusé, même « comme le vôtre ».

À l'import, elle va dans `%LOCALAPPDATA%\Tessera\libraries\<id>\`. Pour un jeu intégré à
Tessera (GTA V Enhanced), le preset officiel n'apporte que la librairie : le réglage intégré
reste tel quel. `tessera plan <jeu>` montre si elle se chargerait (`libraries/<id>`).

## GTA V Enhanced : `gta5-lib`

Build 1.0.1158.16 uniquement, mode histoire (BattlEye coupé par le réglage du jeu).

- **Une frame** : des fonctions appelées une fois par frame sur le thread des scripts du jeu,
  là où les natives peuvent être appelées.
- **Les natives par leur nom** (6 601, table `names-1158.16.txt` d'OpenV, MIT), appelées avec
  le contexte d'appel du jeu ; aussi par l'interface `natives.v1` du SDK.

Côté mod : `src/gta5.rs` (`tessera new mon-mod --game gta5-enhanced` le place).

```rust
mod gta5;

fn start(m: &'static Mod) -> Result<(), String> {
    let gta = gta5::Gta5::get(m)?;
    gta.on_frame(m, |f| {
        let moi = f.call("PLAYER_PED_ID", &[])?[0];
        let (x, y, z) = gta5::vector(&f.call("GET_ENTITY_COORDS", &[moi, gta5::bool(true)])?);
        Ok(())
    })
}
```

Comment la frame est obtenue (comme l'exemple `trainer`) : le handler d'une native dans la
table des natives du jeu (des données, pas du code) est remplacé par celui de la librairie,
qui appelle les fonctions des mods une fois par frame puis le handler du jeu. La native est un
réglage (`frame_native`) : GET_FRAME_TIME par défaut, GET_GAME_TIMER ou PLAYER_PED_ID au
choix. L'exemple `trainer` prend aussi GET_FRAME_TIME : les deux ne tournent pas ensemble.

**Non vérifié** : la librairie n'a pas encore tourné dans le vrai jeu. Elle reprend le code
des exemples `trainer`, `live` et `random-ped` (table des natives, appel des handlers), et
ses tests ne couvrent que ce qui se teste sans le jeu.

## Counter-Strike 2 : `cs2-lib`

Seulement dans un jeu lancé avec `-insecure` (VAC coupé, pas de serveurs officiels) : du code
dans le jeu avec VAC actif ferait bannir le compte. Sans `-insecure`, la librairie reste
éteinte et les mods qui la demandent ne se chargent pas.

- **`create_interface(module, version)`** : la fonction `CreateInterface` que les DLL du jeu
  exportent (vérifié sur le jeu installé, décembre 2026 : engine2, schemasystem, client,
  tier0), appelée comme la déclare le Source SDK public. Exemples de versions présentes dans
  les DLL installés : `SchemaSystem_001`, `Source2EngineToClient001`, `Source2Client002`,
  `GameResourceServiceClientV001`. Ce que sont ces objets n'est pas documenté par Valve.
- **`module(nom)`** : où un DLL du jeu est chargé.
- **`console(commande)`** : une commande et ce qu'elle affiche, par VConsole2 (le jeu lancé
  avec `-tools`), le client de `tessera console`. Bloquant : depuis un thread du mod.

Pas dans la librairie, faute de le savoir à coup sûr : un rappel par frame, les fonctions
virtuelles du système de schémas, la liste des entités.

**Non vérifié** : la librairie n'a pas encore tourné dans le vrai jeu.

## Depuis n'importe quel langage

Chaque librairie publie aussi ses fonctions par leur nom (`call.<id>`, voir
[langages.md](langages.md)) : un mod Lua, WebAssembly, C ou Rust les appelle de la même
façon, et `describe` les liste. `gta5-lib` : `native`, `native_float`, `native_bool`,
`native_vector`, `native_string`, `native_raw`, `on_frame`, `off_frame`, `joaat`, `build`,
`as_float`. `cs2-lib` : `create_interface`, `module`, `console`.

Pour qu'une librairie soit utilisable depuis tous les langages, elle sert ses fonctions avec
`tessera_sdk::call::serve` : une fonction Rust qui reçoit le nom et les valeurs.

## Publier une librairie

Les sources sont dans `libs/<nom>/` (`src/`, `mod/manifest.txt` et ses données, `dev/`).
`scripts/publish-catalog.ps1 -Key <clé>` compile chaque librairie et la met dans le preset
dont l'id est dans son `games`, avant de signer.
