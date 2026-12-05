/* Tessera mod interface, for mods written in C or C++.
 * A mod is a DLL exporting tessera_mod_init; return 0 when the mod is loaded.
 * The layout matches crates/sdk/src/lib.rs (TesseraApi). */
#ifndef TESSERA_H
#define TESSERA_H

#include <stddef.h>
#include <stdint.h>
#include <string.h>

#define TESSERA_ABI_VERSION 1
#define TESSERA_ABI_MINOR 1 /* fields appended after write_memory; see crates/sdk/src/lib.rs */

typedef struct TesseraApi {
    uint32_t abi_version;
    const char *game_id;   /* the loader's game profile, e.g. "gta5-enhanced" */
    uintptr_t module_base; /* the game's main module */
    size_t module_size;
    void (*log)(const char *mod_id, const char *message);
    uintptr_t (*find_pattern)(const char *pattern);                    /* "48 8B ?? 05", 0 if none */
    int (*write_memory)(uintptr_t address, const void *bytes, size_t len); /* 1 when written */
    /* ---- ABI minor 1 ---- */
    uint32_t abi_minor;
    const char *game_version;                       /* "1.0.1158.16", "" when none */
    const void *(*get_interface)(const char *name); /* NULL when none */
    int (*register_interface)(const char *name, const void *table); /* 1 when registered */
} TesseraApi;

/* Registered by a game's backend under "natives.v1" (crates/sdk/src/natives.rs). */
#define TESSERA_NATIVES_V1 "natives.v1"
#define TESSERA_OK 0
#define TESSERA_E_UNAVAILABLE (-1)
#define TESSERA_E_UNKNOWN_NATIVE (-2)
#define TESSERA_E_BAD_ARGS (-3)

typedef struct TesseraNativesV1 {
    uint32_t size; /* sizeof as the backend saw it: read only the fields within */
    int (*status)(void);
    const char *(*describe)(void);
    uint64_t (*resolve)(const char *name);
    int (*invoke)(uint64_t hash, const uint64_t *args, size_t nargs, uint64_t *out, size_t nout);
} TesseraNativesV1;

/* Any game library, by the name of its functions (crates/sdk/src/call.rs): get the table
   with api->get_interface("call.gta5-lib"), then
       TesseraValue args[1] = { TESSERA_STR("PLAYER_PED_ID") }, out[8]; size_t n;
       if (lib->call("native", args, 1, out, 8, &n) == 0) { ... out[0].a ... }
   On failure out[0] is a string saying why. Strings it returns stay valid until this thread's
   next call to the same library. lib->describe() lists its functions. */
#define TESSERA_CALL_PREFIX "call."
enum { TESSERA_NIL = 0, TESSERA_BOOL = 1, TESSERA_INT = 2, TESSERA_FLOAT = 3, TESSERA_STRING = 4, TESSERA_FUNCTION = 5, TESSERA_HANDLE = 6 };

/* BOOL, INT, HANDLE: a; FLOAT: a holds the double's bits; STRING: a = pointer to UTF-8 bytes,
   b = their length; FUNCTION: a = TesseraFunction, b = its user value. */
typedef struct TesseraValue {
    uint32_t kind;
    uint32_t pad;
    uint64_t a;
    uint64_t b;
} TesseraValue;

/* A function given to a library: called with values, from the library's threads. 0 = ran. */
typedef int (*TesseraFunction)(void *user, const TesseraValue *args, size_t nargs);

typedef struct TesseraCallV1 {
    uint32_t size;
    const char *(*describe)(void);
    int (*call)(const char *name, const TesseraValue *args, size_t nargs, TesseraValue *out, size_t cap, size_t *nout);
    int (*release)(uint64_t handle); /* ends what a call that gave this handle started */
} TesseraCallV1;

#define TESSERA_INT_VALUE(x) ((TesseraValue){ TESSERA_INT, 0, (uint64_t)(int64_t)(x), 0 })
#define TESSERA_STR(s) ((TesseraValue){ TESSERA_STRING, 0, (uint64_t)(uintptr_t)(s), (uint64_t)strlen(s) })

#ifdef __cplusplus
#define TESSERA_EXTERN extern "C"
#else
#define TESSERA_EXTERN
#endif

/* In a mod: TESSERA_MOD_INIT { ... return 0; } */
#define TESSERA_MOD_INIT \
    TESSERA_EXTERN __declspec(dllexport) int tessera_mod_init(const TesseraApi *api, const char *mod_dir)

/* Optional: TESSERA_MOD_UNLOAD { undo the mod's hooks and stop its threads; return 0; }
   With it, `tessera dev` replaces the mod in the running game when it is rebuilt (its code
   stays mapped, never run again). Without it, a new build needs the game restarted. */
#define TESSERA_MOD_UNLOAD TESSERA_EXTERN __declspec(dllexport) int tessera_mod_unload(void)

#endif
