# Créer une librairie

Une librairie est un mod (un DLL, `kind = backend`) qui donne des fonctions aux autres mods.
Elle les publie **par leur nom** : un mod Lua, WebAssembly, Rust ou C les appelle de la même
façon, sans que la librairie écrive quoi que ce soit pour chaque langage.

## 1. Le projet

    tessera new ma-lib --library [--game gta5-enhanced]

Ce que vous obtenez :

- `mod\manifest.txt` : `kind = backend`, chargée avant les mods qui la demandent ;
- `mod\describe.txt` : ses fonctions, une par ligne. C'est ce que les mods voient
  (`describe`) et ce que `tessera libs ma-lib` affiche sans le jeu ;
- `src\lib.rs` : ce que fait chaque fonction (la fonction `answer`), avec trois exemples :
  `hello` (un texte), `add` (des entiers), `every` (une fonction rappelée, et un handle).

## 2. L'essayer

    cd ma-lib
    tessera dev --factice

La librairie est compilée, installée dans le dossier des mods et lancée dans le jeu factice.
Puis, dans un autre terminal, un mod qui s'en sert :

    tessera new essai --lua --uses ma-lib
    cd essai
    tessera dev

`essai` est chargé dans le jeu factice qui tourne et appelle les trois fonctions.

## 3. Ajouter une fonction

1. Une ligne dans `mod\describe.txt` : `nom(arguments) -> résultats : ce qu'elle fait`.
2. Une branche dans `answer` (`src\lib.rs`) :

```rust
"distance" => {
    let (x, y) = (a.float(0)?, a.float(1)?);
    vec![Value::Float((x * x + y * y).sqrt())]
}
```

`a.str(i)`, `a.int(i)`, `a.float(i)`, `a.function(i)`, `a.handle(i)` lisent les arguments et
donnent un message clair si l'un manque ou n'est pas du bon type. Un `Err("...")` devient une
erreur dans le langage du mod (une exception en Lua).

## Les valeurs

Rien, booléen, entier, nombre, texte, **fonction** (le mod donne une fonction, la librairie la
rappelle quand elle veut, depuis n'importe quel thread), **handle** (ce qu'un appel a lancé).

Quand un mod s'arrête ou est remplacé, son runtime rend chaque handle reçu : la librairie
reçoit `release(handle)` et arrête ce qui tournait pour lui. Une librairie qui garde une
fonction d'un mod doit donc donner un handle et le libérer dans `release`.

## Ce qu'une librairie peut faire de plus

C'est un mod Rust complet (`tessera_sdk::modkit::Mod`) : hooks (`m.hook_inline`,
`m.hook_import`...), threads, réglages (`setting.*` dans le manifest), signatures. C'est là
que va le code qui touche au jeu ; les mods en script passent par elle.

## Limites

- Une librairie n'est pas remplacée à chaud (d'autres mods tiennent ses fonctions) :
  `tessera dev` l'installe, il faut relancer le jeu.
- Distribuée à d'autres, une librairie est du code qui tourne dans le jeu : Tessera ne
  l'installe depuis un preset que s'il est **officiel** (signé). La vôtre fonctionne dans votre
  dossier des mods ; pour la partager, l'autre personne copie le dossier dans le sien.
