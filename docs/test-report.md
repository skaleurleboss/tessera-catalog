# Rapport de test Tessera — 2026-12-04

Branche `vi-backend`. Tout a été exécuté sur ce PC (Windows 11, Rust 1.100), **sans GTA VI**
et **sans lancer GTA V**. Le « jeu » est `dummy-game.exe` (crates/dummy-game), un processus
témoin qui porte la version synthétique 9.9.9.9 et écrit l'heure toutes les 20 ms (pour voir
quand il est en pause). Les mods de test sont des copies de `tessera_test_mod.dll`
(crates/test-mod), pilotées par un `behavior.txt`. Chaque test utilise un dossier Tessera
jetable (`TESSERA_HOME`), jamais le vrai.

Reproduire :

```powershell
cargo build --release
cargo test --release
powershell -ExecutionPolicy Bypass -File scripts\test-suite.ps1 -Old <target\release d'un build de edce22d>
```

## Résumé

| | Résultat |
|---|---|
| Tests unitaires (`cargo test`) | 14 / 14 PASS |
| Suite de bout en bout, premiers passages (section par section) | **6 FAIL** (B05, B06, C16 : script ; G01 : test ; G05, H03 : loader) + **1 faux PASS** (G06 : loader) |
| Suite de bout en bout, après corrections | **100 / 100 PASS** |
| Tests sur GTA VI | **0** — aucun environnement GTA VI ; rien n'est vérifié sur ce jeu |

**Ce rapport ne dit pas que Tessera fonctionne avec GTA VI.** Il dit que les composants
indépendants du jeu fonctionnent dans un processus témoin, et que le backend VI se comporte
comme prévu (s'éteint, ou s'annonce incomplet) sur ce témoin.

## Erreurs rencontrées et corrections

| Test | Constat au 1er passage | Cause | Correction |
|---|---|---|---|
| G06 | **Remplacé par docs/g06-report.md** (série dédiée, nouveau correctif : la pause vient de l'hôte). Constat initial : le loader tué pendant que le jeu est en pause (init d'un mod) : **le jeu reste figé indéfiniment** (il a fallu le tuer). Le test l'avait d'abord noté PASS à tort : il ne mesurait que les écarts entre ticks, pas leur arrêt. | Seul `tessera.exe` relançait le jeu ; mort, personne ne le faisait. | L'hôte relance aussi le jeu lui-même une fois les mods chargés (`resume_self` dans crates/host/src/lib.rs). Un second « resume » est sans effet. Test réécrit : compte les ticks après la fin de l'init. |
| G05 | Un mod qui panique tue le jeu (attendu), mais le loader attendait encore **20 s** le signal de l'hôte. | Attente sur le seul événement « prêt ». | Le loader attend l'événement **ou** la fin du processus, et dit « the game ended while its mods were loading (exit code …) » (crates/cli/src/inject.rs). |
| H03 | Un mod 1.1 qui lit les champs 1.1 **plante un hôte 1.0** (lecture au-delà de la structure, `0xC0000005`). | Un mod ne peut pas connaître la taille de la structure. | L'hôte exporte `tessera_host_abi_minor` ; le SDK la cherche dans le module qui contient `api.log`. Absente → mineure 0 → les champs 1.1 ne sont jamais lus. |
| G01 | Le faux anti-cheat n'était pas détecté. | Défaut du **test** : il tuait le faux anti-cheat juste avant la session. | Test corrigé (nom de processus distinct). |
| B05, B06, C16 | Échecs au tout premier lancement. | Défauts du **script** (variable PowerShell `$ticks` qui écrasait `-Ticks` ; recherche d'une version que le mod n'avait pas). | Script corrigé. |

## Résultats détaillés (passage final)

### A. Démarrage de tessera.exe

| Id | Test | Résultat | Détail |
|---|---|---|---|
| A01 | no arguments: usage, exit 0 | **PASS** | exit 0 |
| A02 | unknown command: usage | **PASS** | exit 0 |
| A03 | where: uses TESSERA_HOME | **PASS** | data  C:\Users\user\AppData\Local\Temp\tessera-suite-1b4e72b7\a / mods  C:\Users\user\AppData\Local\Temp\tessera-suite-1b4e72b7\a\mods / log… |
| A04 | profiles: gta5-enhanced, gta5 supported; gta6 planned | **PASS** | gta5-enhanced   supported  GTA5_Enhanced.exe      blocked while: BEService.exe, BEService_x64.exe, GTA5_Enhanced_BE.exe / gta5            su… |
| A05 | launch gta6 refused (planned) | **PASS** | tessera: gta6 (Grand Theft Auto VI) is planned, not supported yet: not known yet: exe, install, starter, starter_args, block, builds |
| A06 | run gta6 refused (planned) | **PASS** | tessera: gta6 (Grand Theft Auto VI) is planned, not supported yet: not known yet: exe, install, starter, starter_args, block, builds |
| A07 | --exe/--game cannot step around the gta6 gate | **PASS** | tessera: Something.exe is the profile gta6: use tessera run gta6 (without --exe) |
| A08 | unknown profile: error | **PASS** | tessera: no profile nosuchgame (tessera profiles) |
| A09 | run without a game: error | **PASS** | tessera: which game? (tessera profiles) |
| A10 | game never starts: gives up after --timeout | **PASS** | tessera: waiting for dummy-game.exe (game dummy-game, mods in C:\Users\user\AppData\Local\Temp\tessera-suite-1b4e72b7\a\mods) ... / tessera:… |
| A11 | attach with no game running: error | **PASS** | tessera: dummy-game.exe is not running: start it, or use launch |
| A12 | run with the game already running: error | **PASS** | tessera: dummy-game.exe is already running: close it first, the mods load as it starts |
| A13 | tessera_host.dll missing beside tessera.exe: error | **PASS** | tessera: no C:\Users\user\AppData\Local\Temp\tessera-suite-1b4e72b7\lone\tessera_host.dll (cargo build first) |
| A14 | verify: version and signature of an exe | **PASS** | file      C:\Users\user\Documents\tessera\target\release\dummy-game.exe / version   9.9.9.9 / signature none or not valid (WinVerifyTrust 0x… |
| A15 | verify gta5-enhanced: real signed exe | **PASS** | file      C:\Program Files (x86)\Rockstar Games\Grand Theft Auto V Enhanced\GTA5_Enhanced.exe / version   1.0.1158.16 / signature valid, by … |
| A16 | verify gta6 refused (planned) | **PASS** | tessera: gta6 (Grand Theft Auto VI) is planned, not supported yet: not known yet: exe, install, starter, starter_args, block, builds |
| A17 | user profiles: added, but cannot replace a built-in one | **PASS** | gta5-enhanced   supported  GTA5_Enhanced.exe      blocked while: BEService.exe, BEService_x64.exe, GTA5_Enhanced_BE.exe / gta5            su… |

### B. Hôte dans un processus de test

| Id | Test | Résultat | Détail |
|---|---|---|---|
| B01 | host injected into dummy-game, loader reports resumed | **PASS** | tessera: waiting for dummy-game.exe (game dummy-game, mods in C:\Users\user\AppData\Local\Temp\tessera-suite-1b4e72b7\b\mods) ... / tessera:… |
| B02 | host log: game id and file version 9.9.9.9 read | **PASS** | 1796338138 [host] in pid 16428, game dummy-game (file version 9.9.9.9), main module 0x7ff76bb30000 (0x2a000 bytes), mods C:\Users\user\AppDa… |
| B03 | mod init ran inside the game | **PASS** | 1796338138 [host] in pid 16428, game dummy-game (file version 9.9.9.9), main module 0x7ff76bb30000 (0x2a000 bytes), mods C:\Users\user\AppDa… |
| B04 | game ends normally after injection (exit 0) | **PASS** | game exit 0 |
| B05 | game keeps running after resume (ticks, largest gap < 2 s) | **PASS** | 280 ticks, largest gap 238 ms |
| B06 | game paused while mods init (3 s init -> gap >= 2.8 s), then resumed | **PASS** | largest gap 3225 ms; game exit 0 |

### C. Découverte et chargement des plugins

| Id | Test | Résultat | Détail |
|---|---|---|---|
| C01 | folder starting with _ is off | **PASS** |  |
| C02 | folder starting with . is ignored | **PASS** |  |
| C03 | folder without manifest.txt: skipped, logged | **PASS** |  |
| C04 | mod for another game: skipped | **PASS** |  |
| C05 | entry DLL missing: reported | **PASS** |  |
| C06 | DLL without tessera_mod_init: reported | **PASS** |  |
| C07 | entry with a path (..\x.dll): refused | **PASS** |  |
| C08 | unusable id (a.b): refused | **PASS** |  |
| C09 | two mods with one id: the second is skipped | **PASS** |  |
| C10 | init returning 7: reported, others go on | **PASS** |  |
| C11 | builds = 1.0.0.0 on 9.9.9.9: skipped | **PASS** |  |
| C12 | builds = 9.9.9.* on 9.9.9.9: loaded | **PASS** |  |
| C13 | abi = 2 on a 1.1 host: skipped | **PASS** |  |
| C14 | requires a mod that is not there: skipped | **PASS** |  |
| C15 | requires cycle a<->b: both skipped, no hang | **PASS** |  |
| C16 | kind = backend loads first, its interface reaches a mod that requires it | **PASS** |  |
| C17 | requires orders plain mods (b requires c: c first) | **PASS** |  |
| C18 | count loaded = 6 (dupe, wildbuild, z-base, a-user, c-first, b-second) | **PASS** | loaded 6 |
| C19 | game survives all of the above (exit 0) | **PASS** | game exit 0 |

### D. Manifests (CLI)

| Id | Test | Résultat | Détail |
|---|---|---|---|
| D01 | check: valid manifest, all fields read | **PASS** | id        good / name      Good / version   1.2.3 / games     dummy-game / entry     t_good.dll / kind      mod / builds    9.9.9.9 / requir… |
| D02 | check: entry with a path refused | **PASS** | id        bad / name       / version    / games     dummy-game / entry     ..\evil.dll / kind      mod / builds    any / requires  - / abi  … |
| D03 | check: no manifest.txt | **PASS** | tessera: C:\Users\user\AppData\Local\Temp\tessera-suite-1b4e72b7\d\nowhere\manifest.txt: Le chemin d’accès spécifié est introuvable. (os err… |
| D04 | check VI backend for gta6: profile planned reported | **PASS** | id        gta6-backend / name      GTA VI backend / version   0.1.0 / games     gta6 / entry     tessera_vi.dll / kind      backend (loaded … |
| D05 | install: id with a path refused | **PASS** | tessera: not a usable id: "..\\escape" |
| D06 | install then list: installed mod listed as on | **PASS** | on  bad                      bad                         games: dummy-game / on  badid-src                ..\escape                   games:… |
| D07 | check: old-style manifest (no new keys) still valid | **PASS** | id        hello / name      Hello / version   0.1.0 / games     * / entry     hello.dll / kind      mod / builds    any / requires  - / abi … |

### E. Communication loader ↔ hôte

| Id | Test | Résultat | Détail |
|---|---|---|---|
| E01 | ready event: loader waits for the host, then resumes | **PASS** | tessera: waiting for dummy-game.exe (game dummy-game, mods in C:\Users\user\AppData\Local\Temp\tessera-suite-1b4e72b7\e\mods) ... / tessera:… |
| E02 | send to a mod's channel: answer comes back | **PASS** | echo: hello there |
| E03 | host channel: unknown command -> help | **PASS** | commands: load <mod folder> |
| E04 | send to a channel nobody serves: error, exit 1 | **PASS** | tessera: no mod serves no-such-channel (\\.\pipe\tessera.no-such-channel): Le fichier spécifié est introuvable. (os error 2) |
| E05 | tessera load: mod loaded into the running game | **PASS** | live-t  loaded |
| E06 | tessera load of a mod for another game: refused with reason | **PASS** | e-wrong: made for "othergame", not dummy-game; skipped |
| E07 | tessera load of a folder that does not exist: error | **PASS** | tessera: C:\Users\user\AppData\Local\Temp\tessera-suite-1b4e72b7\nowhere: Le fichier spécifié est introuvable. (os error 2) |
| E08 | 30 live reloads of one mod: all loaded | **PASS** | 30/30 |
| E09 | 10 clients at once on one channel: all answered | **PASS** | 10/10 |
| E10 | game alive after all of it, then ends normally | **PASS** | alive=True exit=0 |

### F. API, vérifiée depuis un mod

| Id | Test | Résultat | Détail |
|---|---|---|---|
| F01 | abi_version | **PASS** | 1 |
| F02 | abi_minor | **PASS** | 1 |
| F03 | game_id | **PASS** | dummy-game |
| F04 | game_version | **PASS** | Some("9.9.9.9") |
| F05 | module_base | **PASS** | 0x7ff76bb30000 vs GetModuleHandle 0x7ff76bb30000 |
| F06 | module_size | **PASS** | 0x2a000 |
| F07 | find_pattern_mz | **PASS** | Some(7ff76bb30000) |
| F08 | find_pattern_wildcard | **PASS** | Some(7ff76bb30000) |
| F09 | find_pattern_malformed | **PASS** |  |
| F10 | find_pattern_empty | **PASS** |  |
| F11 | find_pattern_absent | **PASS** |  |
| F12 | find_pattern_null | **PASS** |  |
| F13 | write_memory_rw | **PASS** | [1, 2, 3, 4] |
| F14 | write_memory_readonly_page | **PASS** | written=true value=9 |
| F15 | write_memory_null_bytes | **PASS** |  |
| F16 | write_memory_zero_len | **PASS** |  |
| F17 | log_null_pointers | **PASS** | survived |
| F18 | register_interface | **PASS** | apitest.33956 |
| F19 | register_interface_duplicate | **PASS** |  |
| F20 | register_interface_whitespace | **PASS** |  |
| F21 | register_interface_null_table | **PASS** |  |
| F22 | get_interface | **PASS** |  |
| F23 | get_interface_unknown | **PASS** |  |
| F24 | get_interface_null | **PASS** |  |

### G. Erreurs et arrêt

| Id | Test | Résultat | Détail |
|---|---|---|---|
| G01 | anti-cheat process running: nothing injected | **PASS** | tessera: waiting for dummy-game.exe (game dummy-game, mods in C:\Users\user\AppData\Local\Temp\tessera-suite-1b4e72b7\g-block\mods) ... / te… |
| G02 | anti-cheat starts after injection: host closes the game (0xBA11) | **PASS** | game exit 47633 after 563 ms |
| G03 | mod init > 20 s: game let go at 20 s, loader says so | **PASS** | largest gap 20125 ms; tessera: waiting for dummy-game.exe (game dummy-game, mods in C:\Users\user\AppData\Local\Temp\tessera-suite-1b4e72b7\… |
| G04 | mod panics in init: game process dies (expected for an in-process mod) | **PASS** | game exit 0xFFFFFFFFC0000409 |
| G05 | mod panics in init: loader notices the game ended, no 20 s wait | **PASS** | loader exit 1 after ~7 s total; tessera: waiting for dummy-game.exe (game dummy-game, mods in C:\Users\user\AppData\Local\Temp\tessera-suite… |
| G06 | loader killed while the game is paused in mod init: game resumes, ends normally | **PASS** | ticks after the init: 349; game exit 0 |
| G07 | game exits on its own with host threads (channel, guard) alive: exit 0, no hang | **PASS** | game exit 0, session 4,4 s |

### H. Compatibilité

| Id | Test | Résultat | Détail |
|---|---|---|---|
| H01 | ABI 1.0 mod (built from edce22d) in the 1.1 host | **PASS** | 1796338271 [hello] hello from inside dummy-game: main module at 0x7ff76bb30000, 0x2a000 bytes / 1796338271 [host] hello 0.1.0 loaded |
| H02 | 1.1 mod that uses only 1.0 fields, in the old 1.0 host | **PASS** | tessera: waiting for dummy-game.exe (game dummy-game, mods in C:\Users\user\AppData\Local\Temp\tessera-suite-1b4e72b7\h-oldhost\mods) ... / … |
| H03 | 1.1 mod using 1.1 fields in the old 1.0 host: sees minor 0, no crash | **PASS** | game exit 0; FAIL checks inside the mod: 2 (expected: those needing 1.1) |
| H04 | GTA V example mods in a process that is not GTA V: no crash | **PASS** | game exit 0; 1796338290 [live] made for GTA V Enhanced 1.0.1158.16; this is gta5-enhanced (0x2a000): not loaded / 1796338290 [host] live: te… |

### H. Backend VI (sur le faux jeu)

| Id | Test | Résultat | Détail |
|---|---|---|---|
| H05 | VI backend, build not in builds.txt: off; probe skipped | **PASS** |  |
| H06 | VI backend, build listed, no table: natives.v1 registered, calls refused | **PASS** |  |
| H07 | VI backend, synthetic table: 2 natives read, invoker missing reported | **PASS** |  |
| H08 | VI backend refuses wildcard builds (9.9.9.*) | **PASS** |  |

### H. Stabilité

| Id | Test | Résultat | Détail |
|---|---|---|---|
| H09 | 10 launch/inject/exit cycles | **PASS** | 10/10 |
| H10 | attach into a running game | **PASS** | tessera: waiting for dummy-game.exe (game dummy-game, mods in C:\Users\user\AppData\Local\Temp\tessera-suite-1b4e72b7\h-attach\mods) ... / t… |

## Ce qui n'a pas pu être testé ici

### Nécessite le véritable environnement GTA VI PC (version officielle, copie achetée)

| Ce qu'il faut tester | Pourquoi ce n'est pas possible maintenant |
|---|---|
| `tessera launch gta6` / `run gta6` démarre le jeu et injecte l'hôte | Pas de version PC ; profil `planned` (nom de l'exe, dossiers, lanceur, option solo inconnus) |
| Signature de l'exe GTA VI = `Rockstar Games, Inc.` | Valeur reprise de GTA V, à confirmer avec `tessera verify` sur le vrai exe |
| Version de l'exe acceptée par `builds` (profil + `VI/backend/mod/builds.txt`) | Aucune version connue ; listes vides |
| Le jeu supporte d'être mis en pause puis repris pendant le chargement | Testé seulement sur le témoin et (avant ces changements) sur GTA V |
| Le garde anti-cheat ferme le jeu si l'anti-cheat démarre | Noms des processus anti-cheat de GTA VI inconnus |
| Table des natives `natives-<build>.txt` réelle | Doit être produite depuis la copie achetée, sans déchiffrement ni contournement ; testée seulement avec 2 natives synthétiques |
| Appel d'une native (`natives.v1.invoke`) | Invoker non écrit : mécanisme d'appel inconnu ; `invoke` répond `E_UNAVAILABLE` |
| Stabilité en jeu (missions, sauvegardes, durée) | Aucun jeu |

### Pas testé ici, mais testable sans GTA VI

| Ce qui manque | Note |
|---|---|
| **Non-régression dans le vrai GTA V Enhanced** | Pas relancé dans cette session. Couvert indirectement : profils identiques (test unitaire), `verify gta5-enhanced` sur le vrai exe (A15), mods GTA V chargés dans le témoin sans plantage (H04 : ils se désactivent car ce n'est pas GTA V). À faire : `examples\gta5-scripts\launch.ps1`. |
| Loader tué **entre** la mise en pause et l'arrivée de l'hôte | Fenêtre de quelques ms : le jeu resterait figé (l'hôte n'est pas encore là pour le relancer). Non reproduit ; risque résiduel connu. |
| Hôte bloqué par le verrou du chargeur Windows (cas « let go early ») | Le témoin ne tient jamais ce verrou ; chemin de code non exercé. |
| Exécution sans droits admin vers un jeu lancé en admin (erreur 5) | Non simulé. |
| Mod qui fait planter le jeu **après** son init | Seule la panique pendant l'init est testée (G04/G05). |
| Déchargement d'un mod | N'existe pas (chargement seulement), donc rien à tester. |
