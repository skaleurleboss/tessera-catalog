# G06 — tessera.exe tué pendant que le jeu attend ses mods

2026-12-04, branche `vi-backend`, sur ce PC. Jeu témoin : `dummy-game.exe` (écrit l'heure
toutes les 20 ms dans un fichier, et garde un **canari** : un de ses propres threads créé
suspendu, qu'il ne relance jamais). Mesures prises **sur le jeu**, pas sur le code de retour
du loader :

- **pause** : le plus long intervalle entre deux traces ;
- **reprise** : première trace écrite après le moment où `tessera.exe` est tué, nombre de
  traces ensuite, code de sortie du jeu (vivant 12 s, déclaré **figé** s'il n'a pas fini en
  25 s) ;
- **canari** : s'il écrit `WOKE`, le processus a été relancé plus de fois qu'il n'a été mis en
  pause (un thread que le jeu garde suspendu a été réveillé).

Pour tuer le loader à un point précis, des crochets de test le font attendre à cet endroit
(`TESSERA_TEST_STALL`, `TESSERA_TEST_HOST_STALL`), sans effet quand ils ne sont pas définis.
Script : `scripts/g06-series.ps1 -Reps 10`. Chaque scénario est rejoué avec 5 délais
différents (deux fois chacun) entre le point d'ancrage et la mise à mort.

## Les trois étapes

| Étape | Code | Résultat |
|---|---|---|
| 1. Reproduction | `8d5626f` + crochets de test (le loader met le jeu en pause de l'extérieur ; l'hôte fait aussi un `NtResumeProcess`) | **14 PASS / 16 FAIL** sur 30 |
| 2. Premier correctif | jeton de reprise unique + processus gardien | **25 PASS / 5 FAIL** sur 30 |
| 3. Correctif retenu | l'hôte met le jeu en pause **de l'intérieur** et le relance lui-même ; le loader ne met plus rien en pause | **70 PASS / 0 FAIL** sur 70 |

### 1. Reproduction (avant correctif)

| Scénario | Résultat | Constat |
|---|---|---|
| C0 témoin, rien n'est tué | 0/5 | **canari réveillé** dans les 5 cas : le loader et l'hôte relançaient tous deux le processus |
| S1 tué juste après la mise en pause, hôte pas encore injecté | 0/5 | **jeu figé** dans les 5 cas (le correctif du 2026-12-03 ne couvrait pas ce cas) |
| S2 tué pendant l'init des mods | 4/5 | le 5e : le jeu a été mis en pause pendant son propre démarrage ; le chargement de l'hôte a attendu 10 s, puis double relance → canari réveillé |
| S3a tué après l'injection, hôte immobile 3 s | 5/5 | |
| S3b tué juste après la création du thread de l'hôte | 5/5 | |
| S4 loader et tous les `tessera.exe` tués | 0/5 | jeu figé |

Logs : `docs/g06-logs/before/` (`S1-1-d0.log` : jeu figé ; `C0-2-d0.log` : canari ;
`S2-5-d2800.log` : pause pendant le démarrage du jeu).

### 2. Premier correctif : jeton + gardien (abandonné)

Un sémaphore nommé à usage unique (une seule relance possible) et un second `tessera.exe`
« gardien » qui relance le jeu si le loader meurt. S1, S2, S3a, S3b et C0 : 25/25. Mais
**S4 : 0/5, jeu figé** quand le gardien est tué avant le loader : la reprise dépendait encore
d'un processus extérieur au jeu. Résumé : `docs/g06-logs/fix1/summary.txt`.

### 3. Correctif retenu : la pause vient de l'hôte

- `tessera.exe` injecte l'hôte **sans** mettre le jeu en pause, puis attend seulement pour
  rendre compte (crates/cli/src/inject.rs).
- L'hôte (crates/host/src/pause.rs) attend la fin du thread qui l'a chargé, lance un
  **chien de garde de 20 s**, suspend chaque autre thread du jeu (plusieurs passes, liste
  allouée d'avance), charge les mods, puis relance **exactement les threads qu'il a
  suspendus, une seule fois** (le chien de garde le fait à 20 s si un mod bloque).
- Le gardien et le jeton sont retirés.

Conséquences : tuer `tessera.exe` à n'importe quel moment ne peut plus figer le jeu ; les
threads que le jeu suspend lui-même ne sont jamais réveillés ; le cas « jeu mis en pause
pendant son démarrage » disparaît (le jeu tourne pendant que l'hôte se charge).

## Résultats finaux (10 exécutions par scénario)

| Scénario | Point d'arrêt | Délais avant kill (ms) | PASS | Pause mesurée (ms) | Reprise après le kill (ms) | Canari |
|---|---|---|---|---|---|---|
| C0 | rien n'est tué | — | 10/10 | 438–459 | — | endormi |
| S0 | loader tué **avant l'injection** | 0, 300, 1000, 2000, 3200 | 10/10 | 29–39 (jamais en pause) | 4–21 | endormi |
| S1 | tué **juste après la mise en pause** (hôte immobile 4 s après la pause) | 0, 150, 600, 1500, 3000 | 10/10 | 4445–4476 | 1216–4242 (fin de l'immobilisation + init) | endormi |
| S2 | tué **pendant l'init des mods** (3 s) | 100, 700, 1500, 2300, 2800 | 10/10 | 3136–3165 | 109–2822 (fin de l'init) | endormi |
| S3a | tué **avant que l'hôte prenne le relais** (hôte chargé, immobile 3 s avant la pause) | 0, 400, 1200, 2000, 2700 | 10/10 | 436–479 (pause plus tard, par l'hôte) | 1–21 | endormi |
| S3b | tué **juste après la création du thread de l'hôte** | 0, 150, 600, 1500, 3000 | 10/10 | 437–461 | 1–358 | endormi |
| S4 | **tous** les `tessera.exe` tués, pendant la pause | 0, 600, 1500, 3000, 3500 | 10/10 | 4435–4475 | 710–4246 | endormi |

Dans S1, S2 et S4, la « reprise après le kill » est le temps qui restait à l'hôte : le jeu ne
reprend pas plus tôt parce que les mods ne sont pas encore chargés, puis reprend sans aide.
Dans chaque cas, le jeu a fini normalement (code 0) et a écrit des centaines de traces après
la mise à mort. Résultats : `docs/g06-logs/final/results.csv` ; logs représentatifs dans
`docs/g06-logs/final/` ; les 70 logs complets sont régénérés dans `target/g06/`.

Extrait (S1, tué 600 ms après la pause) :

```
1796364484 [host] game paused (5 threads) while the mods load
1796364484 [host] test stall after the pause: 4000 ms
1796364488 [slow] init done
1796364488 [host] slow  loaded
1796364488 [host] 1 mod(s) loaded; the game goes on
```
(`loader alive at kill+: False` ; 257 traces après la mise à mort ; sortie 0 ; canari endormi.)

Après le correctif, la suite complète (`scripts/test-suite.ps1`) donne 97/97 PASS, et les
tests de compatibilité avec l'ancien build (H01–H03) 10/10 dans leur section.

## Risques résiduels

| Risque | État |
|---|---|
| L'hôte se bloque sur un verrou tenu par un thread du jeu qu'il a suspendu (tas, verrou du chargeur) | Non reproduit (le témoin ne tient pas de tels verrous). Le chien de garde relance le jeu après **20 s** : gel de 20 s au plus, pas indéfini. Ce risque existait déjà quand le loader mettait le jeu en pause de l'extérieur. |
| Le jeu tourne quelques millisecondes de plus avant la pause (chargement de l'hôte, lecture de session) | Changement de comportement voulu ; mesuré seulement sur le témoin. **Non vérifié dans GTA V** (ni GTA VI). |
| Un thread créé par le jeu entre la dernière passe d'énumération et la fin de la pause n'est pas suspendu | 5 passes ; non observé. |
| Plus de 8192 threads | Les suivants ne sont pas suspendus. |
| Ancien `tessera.exe` (qui met en pause de l'extérieur) avec le nouvel hôte | Comptes de suspension cohérents sur le papier ; **non testé**. |
| Hôte qui plante | Le jeu meurt avec lui (mod dans le processus) : hors du périmètre de G06. |
| Mise à mort par autre chose que `TerminateProcess` (plantage du loader, fermeture de session) | Même effet attendu (le loader ne tient plus rien) ; seul `TerminateProcess` a été testé. |

**G06 est corrigé et validé sur le processus témoin uniquement.** Rien ici n'a été vérifié
dans GTA V ni dans GTA VI.
