Counter-Strike 2 - official Tessera preset

Starts the game with -insecure (VAC off: no official servers, offline and community servers
that allow it) and -tools (the console Tessera talks to). Mods are never loaded into a game
started without -insecure.

cs2-lib, the library for mod makers, loads only when a mod needs it (requires = cs2-lib):
CreateInterface of the game's DLLs, where they are loaded, the console and its output.

For mod makers: tessera new my-mod --game cs2
