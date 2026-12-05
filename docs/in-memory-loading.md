# Loading mods from memory: study and decision

Question: should `tessera_host.dll` load mod DLLs from a buffer in memory (manual mapping)
instead of `LoadLibraryW` on a file?

## What Tessera does today

- The host loads each mod with `LoadLibraryW`, from its folder.
- `tessera load` (live loading) first copies the DLL to `<mod>\.loaded\<time>-<name>.dll`
  and loads the copy: Windows hands back an already-loaded DLL by path, so a rebuilt mod
  needs a new path to come in as new code, and the original stays free to be rebuilt.
- The host itself is copied to `%LOCALAPPDATA%\Tessera\bin` before injection for the same
  reason (a running game locks the file it loaded).

## What loading from memory would take

A mapper has to do by hand what the Windows loader does: map sections at their alignment,
apply base relocations, resolve imports (including delay-loads and API sets), run TLS
callbacks, register the exception tables (`RtlAddFunctionTable` for x64 unwinding, or every
panic/C++ exception crashes), set page protections, call `DllMain`, and keep the module
somewhere `GetModuleHandle`/`GetProcAddress` on itself still work. Debuggers, profilers and
crash dumps do not see such a module (no entry in the loader's list, no symbols).

## Decision

Not implemented, and not planned:

1. Nothing in Tessera needs it. The two real needs (a rebuilt DLL coming in as new code, no
   locked files) are met by loading a fresh copy, which keeps the module visible to
   debuggers, crash dumps and `GetModuleHandle`.
2. Its main practical use is making code invisible to whatever lists a process's modules:
   that is how anti-cheat and integrity checks are evaded, which this project rules out.
3. It moves crash-prone loader work (unwinding, TLS, imports) into Tessera for no gain.

If an environment ever does need it (for instance a platform where mods ship packed inside
one archive), the place for it is a second loader behind the same `load_one` step in
`crates/host/src/lib.rs`, still producing a module listed with the loader, e.g. by writing
the buffer to a temporary file and using `LoadLibraryExW`. The manifest and API would not
change.
