# Écrire un mod dans n'importe quel langage

Un mod est un dossier avec un `manifest.txt` et une **entrée** : `entry = …`. Son extension
dit qui la fait tourner :

| `entry =` | Qui la fait tourner | Langages |
|---|---|---|
| `mon_mod.dll` | l'hôte, directement | Rust, C, C++, et tout ce qui produit un DLL Windows |
| `main.lua` | `lua-lib`, livré avec Tessera | Lua 5.4, sans rien compiler |
| `mon_mod.wasm` | `wasm-lib`, livré avec Tessera | tout ce qui compile en WebAssembly : Rust, C, C++, Zig, Go, AssemblyScript… |

Un mod `.lua` ou `.wasm` demande son runtime sans avoir à l'écrire : c'est comme s'il avait
`requires = lua-lib` (ou `wasm-lib`). Le runtime ne se charge que si un tel mod est là.
`tessera` copie les runtimes dans `%LOCALAPPDATA%\Tessera\libraries\` en préparant l'hôte.

```powershell
tessera new mon-mod --lua                       # un dossier : manifest.txt et main.lua
tessera new mon-mod --wasm                      # un projet Rust compilé en WebAssembly
tessera new mon-mod --lua --game gta5-enhanced  # avec la librairie du jeu
tessera dev --factice                           # l'essayer ; puis tessera dev dans le jeu
```

`tessera dev` marche pareil pour les trois : chaque enregistrement remplace le mod dans le
jeu qui tourne. Un script n'a rien à compiler, il est relu. Pour `--wasm` en Rust, il faut une
fois `rustup target add wasm32-unknown-unknown`.

## Les librairies, depuis n'importe quel langage

Chaque librairie de jeu (`gta5-lib`, `cs2-lib`…) répond **par le nom de ses fonctions**, avec
des valeurs que tous les langages ont : rien, booléen, entier, nombre, texte, fonction,
handle. Une fonction ajoutée à une librairie est donc disponible tout de suite en Lua, en
WebAssembly, en C et en Rust, sans rien écrire pour chaque langage.

`describe` liste les fonctions d'une librairie, dans tous les langages.

**Lua**

```lua
local gta5 = tessera.lib("gta5-lib")
print(gta5.describe())
gta5.on_frame(function()
    local moi = gta5.native("PLAYER_PED_ID")
    local x, y, z = gta5.native_vector("GET_ENTITY_COORDS", moi, true)
end)
```

**WebAssembly (Rust)** : une fonction se donne par le nom d'un export du module.

```rust
mod tessera;
use tessera::{Lib, Value};

#[no_mangle]
pub extern "C" fn tessera_start() -> i32 {
    let _ = Lib("gta5-lib").call("on_frame", &[Value::function("frame")]);
    0
}

#[no_mangle]
pub extern "C" fn frame(args: *mut u8, len: usize) {
    let _ = tessera::args(args, len);
    let moi = Lib("gta5-lib").call("native", &[Value::str("PLAYER_PED_ID")]);
}
```

**Rust (DLL)** : `tessera_sdk::call::Library::get(m.api(), "gta5-lib")`, puis
`.call("native", &[Value::Str("PLAYER_PED_ID".into())])`. Le fichier `gta5.rs` de la
librairie reste là pour qui préfère des fonctions typées.

**C / C++ (DLL)** : `api->get_interface("call.gta5-lib")` donne un `TesseraCallV1`
(`tessera.h`), puis `lib->call("native", args, 1, out, 8, &n)`.

Les erreurs reviennent comme des erreurs du langage : une exception Lua (attrapable avec
`pcall`), un `Err` en Rust, un code non nul en C, avec le message de la librairie
(`gta5-lib.native: natives are called from an on_frame function only`).

Une fonction donnée à une librairie (`on_frame`…) est retirée toute seule quand le mod est
remplacé ou arrêté : pas de fonction orpheline dans le jeu.

## Lua : ce que le script a sous la main

```lua
tessera.id, tessera.game, tessera.game_version
tessera.log("bonjour", 42)                 -- print fait pareil
tessera.setting("vitesse")                 -- setting.vitesse du manifest, déjà typé
tessera.every(1000, function() ... end)    -- toutes les secondes (renvoyer false arrête)
tessera.after(500, function() ... end)     -- une fois
tessera.serve(function(ligne) return "reçu " .. ligne end)   -- tessera send <id> ...
tessera.on_unload(function() ... end)
tessera.lib("gta5-lib")                    -- une librairie
```

La bibliothèque standard de Lua est là, sauf `os.exit` (il fermerait le jeu).

## WebAssembly : le contrat, pour tout langage

Le module exporte `memory`, `tessera_start` (`() -> i32`, 0 = démarré), et au besoin
`tessera_stop` et `tessera_alloc(len) -> ptr`. Il importe du module `"tessera"` : `log`,
`setting`, `call`, `every`, `serve`, `reply`. Le détail (signatures, codage des valeurs) est
en tête de `libs/wasm/src/lib.rs`. `src/tessera.rs` (mis par `tessera new --wasm`) l'emballe
pour Rust ; un autre langage suit le même contrat.

Le module est interprété : il ne voit que ces fonctions-là. Un appel qui tourne trop longtemps
(une boucle infinie) est arrêté au lieu de bloquer le jeu.

## Ce qui reste en DLL

Une librairie de jeu reste un DLL : c'est elle qui touche au jeu (hooks, mémoire). Les mods
en script ou en WebAssembly passent par elle. Un mod qui doit poser ses propres hooks reste
un DLL (Rust ou C).

**Vérifié** dans le jeu factice (`scripts/e2e-dev.ps1`) : un mod Lua et un mod WebAssembly
appellent une librairie, sont rappelés depuis un thread de la librairie, reçoivent ses
erreurs, répondent sur leur canal, et le mod Lua est remplacé à chaud.

**Non vérifié** : dans les vrais jeux (avec `gta5-lib` ou `cs2-lib`), et le coût d'un appel
de native depuis un script à chaque frame.
