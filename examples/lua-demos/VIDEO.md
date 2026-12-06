# Tessera launch video: GTA V Enhanced Lua demos

Tagline: **"Mod any Windows game. Live."**

Target: 45 to 60 seconds, plus a 15-second cut for GIF and Shorts.
Footage: GTA V Enhanced 1.0.1158.16, story mode, a terminal and the editor side by side.
Nothing shown here is recorded yet. Every on-screen action must be captured in-game.

## Full cut (about 55 s)

| # | Time | Shot | What we see | User action | On-screen text | Duration |
|---|------|------|-------------|-------------|----------------|----------|
| 1 | 0:00 | Cold open | Los Santos at dusk, no HUD. Hard cut to the editor. | none | "Mod any Windows game. Live." | 4 s |
| 2 | 0:04 | Terminal | `tessera dev` running. The log says the hot-reload mod is loaded. | Types `tessera dev` | "tessera dev" | 4 s |
| 3 | 0:08 | Editor | `hot-reload/main.lua` on screen. The banner colour and text are visible. | none | "This is the whole mod." | 3 s |
| 4 | 0:11 | In game | The blue banner with "Mod any Windows game. Live." across the top. | none | none | 2 s |
| 5 | 0:13 | Editor and game, split | Same banner, the editor beside it. | Changes `COLOR` to red and `TEXT` to something funny, then saves | "Save." | 6 s |
| 6 | 0:19 | In game, after | Red banner appears in under a second. No restart. The camera does not cut. | none | "No restart. No recompile." | 5 s |
| 7 | 0:24 | Terminal | The `tessera dev` window shows the mod replaced. | none | "The old copy steps out first" | 3 s |
| 8 | 0:27 | In game, HUD | `hud` mod: speed, clock, position top left. Drive a car. | Drives | "A HUD in 35 lines of Lua" | 6 s |
| 9 | 0:33 | Terminal and game | `tessera send console weather snow`, then `time 0`. Snow on the ground, the clock jumps to midnight. | Types the two commands | "Drive the game from a terminal" | 6 s |
| 10 | 0:39 | App, then game | The spawner's settings form in the app. The player presses E and the vehicle appears 6 m in front, on the ground. | Types a vehicle name in the form, then presses E in game | "Settings in a form, no code change" | 6 s |
| 11 | 0:45 | Chaos | Weather and time of day change every 2 s. Quick cuts. | Turns the mod on in the app; at the end `tessera send chaos stop` | "Chaos mode" | 5 s |
| 12 | 0:50 | Outro | Tessera logo, site, Discord. Disclaimer. | none | "tessera-loader.github.io/tessera" / "discord.gg/b5K3XgPTrY" / "Not affiliated with Rockstar Games or Take-Two Interactive." | 6 s |

Total: about 55 s.

Voiceover (optional, keep it short):
- 0:00 "Tessera loads mods into Windows games that were never built for them."
- 0:13 "Change a value, save, and the game updates. Nothing restarts."
- 0:33 "Scripts are read, not compiled."
- 0:45 "Lua, WebAssembly, C or Rust. Same API."

## Short cut (15 s, GIF or Shorts)

| Time | Shot | On-screen text |
|------|------|----------------|
| 0:00-0:03 | Banner is blue, "Mod any Windows game. Live." | "Mod any Windows game. Live." |
| 0:03-0:08 | User changes the colour to red, saves | "Save." |
| 0:08-0:11 | Red banner appears in game, no restart | "No restart." |
| 0:11-0:15 | Snow starts, vehicle spawns in front of the player | "tessera-loader.github.io/tessera" / small print: "Not affiliated with Rockstar Games or Take-Two Interactive." |

## Notes for the editor

- Keep the code on screen at least 3 seconds per shot, so it can be read.
- Use the real save-to-update delay in the cut. Do not speed it up.
- Do not show the Tessera signing keys, the `tessera-cles` folder or any file path outside the project.
- Do not show online mode, anti-cheat or any other game build.
- Do not use any footage of GTA VI.
