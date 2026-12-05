# Votre premier mod en 5 minutes

Il faut Tessera compilé (`cargo build --release`) et Rust (<https://rustup.rs>). Pour un mod
en C, il faut à la place Visual Studio Build Tools avec « Développement Desktop en C++ ».

## 1. Créer le projet

    tessera new mon-mod

Cela crée `mon-mod\` :

- `src\lib.rs` : le code du mod ;
- `mod\manifest.txt` : son identité (id, version, jeux, réglages) ;
- `.tessera-sdk\` : le SDK de votre Tessera (remis à jour par `tessera dev`, ne pas modifier).

Pour un jeu précis : `tessera new mon-mod --game gta5-enhanced` (ou `--game cs2`). Si le
preset officiel du jeu a apporté sa librairie, le projet la reçoit dans `src\` (voir
[libraries.md](libraries.md)). En C : `tessera new mon-mod --c`.

Sans compilateur : `tessera new mon-mod --lua` (un script Lua), ou `--wasm` (WebAssembly,
donc n'importe quel langage qui y compile). Voir [langages.md](langages.md).

## 2. L'essayer sans le jeu

    cd mon-mod
    tessera dev --factice

`tessera dev` compile le mod, l'installe dans le dossier des mods, lance un jeu factice
(`dummy-game.exe`) avec le mod dedans et affiche le journal en direct :

    tessera: built and installed in 4.2 s
    tessera: stand-in game started (pid 1234), as factice: ...
      | 1796... [mon-mod] mon-mod 0.1.0 started in factice
      | 1796... [mon-mod] hello

Laissez-le tourner. Dans un autre terminal :

    tessera send mon-mod ping        # répond « mon-mod got: ping »

## 3. Changer le code, sans redémarrer

Modifiez `src\lib.rs` et enregistrez. `tessera dev` recompile et **remplace le mod dans le
jeu qui tourne** :

    tessera: a change: building again
      | ... [host] (live) mon-mod: the copy in the game stopped and undid its hooks
      | ... [mon-mod] mon-mod 0.1.0 started in factice

L'ancienne copie a retiré ses hooks, arrêté ses threads et fermé ses canaux avant que la
nouvelle démarre. Une erreur de compilation n'arrête rien : le jeu garde la version d'avant.

## 4. Dans le vrai jeu

Lancez le jeu par Tessera (`tessera run <jeu>` puis le jeu, ou `tessera launch <jeu>`), puis
dans le dossier du mod :

    tessera dev

Même chose qu'avec `--factice`, mais dans le jeu : chaque enregistrement remplace le mod.
Sans jeu lancé, le mod est installé et se charge au prochain démarrage.

## Ce que le mod a sous la main

```rust
use tessera_sdk::modkit::Mod;

fn start(m: &'static Mod) -> Result<(), String> {
    m.log("une ligne dans le journal");
    let vitesse = m.settings().float("vitesse").unwrap_or(1.0);   // setting.vitesse du manifest
    m.every(std::time::Duration::from_secs(1), |m| m.log("tic"));  // une boucle, arrêtée au remplacement
    m.serve("mon-mod", |ligne| format!("reçu {ligne}"))?;           // tessera send mon-mod ...
    let adresse = m.signature("joueur")?;                          // signatures\<jeu>.txt
    // Hooks, retirés au remplacement :
    // unsafe { m.hook_inline(adresse, mon_detour as *const () as usize)? };
    // unsafe { m.hook_import("kernel32.dll", "Sleep", mon_sleep as *const () as usize)? };
    Ok(())
}

tessera_sdk::mod_main!(start);
```

- `mod_main!` lit l'id dans `manifest.txt`. Une panique est écrite dans le journal au lieu de
  faire planter le jeu ; une erreur renvoyée par `start` est journalisée et les hooks déjà
  posés sont retirés.
- Le corps d'un détour (une fonction appelée par le jeu) va dans
  `tessera_sdk::modkit::guard("nom", || { ... })` : une panique ne doit pas traverser le code
  du jeu.
- Un hook inline (`hook_inline`) ne copie que des instructions qu'il décode à coup sûr ;
  sinon il refuse en donnant les octets, plutôt que de deviner.

## Le journal

    tessera log           # les 40 dernières lignes
    tessera log -f        # et la suite, en direct

## En C

`tessera new mon-mod --c` donne `src\mod.c`, `src\tessera.h` et `build.cmd`. `tessera dev`
compile avec `build.cmd`. Pour que `tessera dev` puisse remplacer le mod dans le jeu, gardez
`TESSERA_MOD_UNLOAD` et défaites-y ce que le mod a fait (hooks, threads) avant `return 0`.
