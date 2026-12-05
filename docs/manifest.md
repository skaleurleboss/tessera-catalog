# Le manifest (manifest.txt)

Chaque mod a un `manifest.txt` à côté de son entrée : des lignes `clé = valeur`, `#` pour
les commentaires. `tessera check <dossier>` le lit comme l'hôte le lira.

```
id = mon-mod                 # lettres minuscules, chiffres, tirets
name = Mon mod
version = 0.1.0
games = gta5-enhanced        # ids de profils séparés par des virgules, ou * pour tous
entry = mon_mod.dll          # ou main.lua, ou mon_mod.wasm
```

Facultatif :

```
kind = backend               # une librairie : chargée avant les mods
builds = 1.0.1158.16         # versions du jeu (1.0.1158.* pour toutes celles-là)
requires = ma-lib >=1.2      # nécessaire, chargé avant ; une plage de versions en option
recommends = minimap         # mieux avec : un avertissement s'il manque
conflicts = vieux-hud        # se marche dessus : les deux chargés, avec un avertissement
breaks = vieux-trainer <2    # ne peut pas tourner à côté : ce mod n'est pas chargé
reason.vieux-trainer = les deux modifient l'horloge
after = outils-camera        # chargé après lui s'il est là (before = ... aussi)
abi = 1                      # la version mineure de l'API dont il a besoin
update_url = https://exemple.org/mon-mod.json
setting.vitesse = float 1.0 0.1..10 : Vitesse du joueur
```

## Réglages

`setting.<nom> = <type> <défaut> [plage ou choix] : <libellé>`, avec pour type `bool`,
`int`, `float`, `choice a|b|c` ou `text`. L'app en fait un formulaire ; les valeurs vont dans
`settings.txt` dans le dossier du mod. En Lua : `tessera.setting("vitesse")` ; en Rust :
`m.settings().float("vitesse")`.

## Versions

Comme Fabric : `1.2.3`, `>=1.2`, `<2`, `^1.2` (même premier nombre), `~1.2` (mêmes deux
premiers), `1.x`, `*`. Des conditions séparées par des espaces doivent toutes tenir ; `|`
sépare des alternatives. Deux copies d'un même mod : la plus récente est chargée.

## Où

Les mods sont dans `%LOCALAPPDATA%\Tessera\mods\<id>\` (`tessera where`). Un dossier dont le
nom commence par `_` est éteint. Les librairies des presets officiels et les runtimes sont
dans `%LOCALAPPDATA%\Tessera\libraries\` ; une copie du même id dans les mods passe avant.
