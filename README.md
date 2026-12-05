# Catalogue de presets Tessera

Publié sur https://skaleurleboss.github.io/tessera-catalog/ à chaque push sur `main`
(workflow `.github/workflows/pages.yml`).

- `index.json` : la liste des presets, avec le SHA-256 de chaque fichier.
- `<id>.tesa` : les presets officiels, signés.
- `index.html` : la page du catalogue.

## Mettre à jour

Depuis le dépôt de Tessera, signer les presets directement dans ce dossier :

```powershell
.\scripts\publish-catalog.ps1 -Key D:\cles\tessera-officiel.key -Out C:\Users\user\Documents\tessera-catalog
```

Puis commit et push ici. La clé privée ne doit jamais être dans ce dépôt.

Dans l'app Tessera : Réglages > adresse du catalogue =
`https://skaleurleboss.github.io/tessera-catalog/`
