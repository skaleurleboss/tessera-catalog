# Presets `.tesa` et catalogue officiel

Un preset décrit un jeu pour Tessera (exécutable, démarrage, anti-cheat, contrôles). Il se
partage en fichier `.tesa` : une archive zip avec `preset.txt` (obligatoire, même format que
les profils, plus `version = n`), et facultativement `icon.png`, `README.txt`, `library/` (la
librairie du jeu pour les mods, voir [libraries.md](libraries.md)) et `SIGNATURE`.

## Officiel ou pas

Un `.tesa` est **officiel** seulement s'il est signé (Ed25519) par une clé listée dans
`presets/official-keys.txt`, intégrée à `tessera.exe` et à l'app à la compilation. La signature
couvre tous les fichiers de l'archive : un seul octet changé, et le preset est refusé comme
« faux preset officiel ». Un preset officiel est revérifié à chaque lecture des profils.

Un `.tesa` non signé ou signé par une autre clé ne devient jamais officiel. Il peut seulement
être importé comme preset à vous (`--as-mine`, ou le bouton « Importer comme preset à vous »),
sous un id libre. Rien ne remplace un preset intégré.

## Créer la clé officielle (une fois)

    tessera preset keygen D:\cles\tessera-officiel.key

La clé privée reste hors du dépôt, jamais commitée ni publiée. Collez la clé publique affichée
dans `presets/official-keys.txt`, puis recompilez.

## Publier le catalogue (GitHub Pages)

1. Un dossier par preset dans `presets/src/<id>/` (`preset.txt`, etc.). Une librairie de
   `libs/` dont `games` est cet id y est ajoutée à la publication (voir [libraries.md](libraries.md)).
2. Le site et le catalogue sont dans `site/` (la page `index.html`, `index.json`, les `.tesa`).
3. `.\scripts\publish-catalog.ps1 -Key D:\cles\tessera-officiel.key` : signe chaque dossier
   dans `site\<id>.tesa` et réécrit `site\index.json` (refuse tout fichier non officiel). Pour
   ne publier qu'une partie des presets : `-Out` vers un dossier temporaire, puis copier les
   `.tesa` voulus dans `site\` et lancer `tessera preset index site`.
4. Commit et push de `site/` sur `main` : le workflow `.github/workflows/pages.yml` le publie
   (réglage du dépôt : Pages > Source > GitHub Actions).
5. Dans l'app : Réglages > adresse du catalogue, `https://tessera-loader.github.io/tessera/`.

L'app télécharge `index.json`, puis chaque fichier : son SHA-256 doit correspondre à l'index,
puis sa signature doit être officielle. Seul `https://` est accepté, 16 Mio au plus par fichier.

## Commandes

    tessera preset pack <dossier> [-o f.tesa]            un preset à vous, non signé
    tessera preset sign <dossier> --key <clé> [-o f.tesa]
    tessera preset verify <f.tesa>
    tessera preset import <f.tesa> [--as-mine]
    tessera preset index <dossier>

L'app importe aussi par le bouton Importer, par glisser-déposer, ou en ouvrant un `.tesa`
avec `tessera-app.exe <fichier.tesa>`.
