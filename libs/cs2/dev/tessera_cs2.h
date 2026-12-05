/* Counter-Strike 2 for mods written in C or C++: the interface of cs2-lib, the library of the
 * official cs2 preset. The mod's manifest needs `requires = cs2-lib`; the game must be started
 * with -insecure (the library stays off otherwise: VAC).
 *
 *   const TesseraCs2V1 *cs = api->get_interface(TESSERA_CS2_V1);
 *   void *schema = cs->create_interface("schemasystem.dll", "SchemaSystem_001");
 *
 * create_interface calls the module's exported CreateInterface as the public Source SDK
 * declares it; what the object is, is not documented by Valve. console() goes through
 * VConsole2 (game started with -tools) and blocks: never from one of the game's threads.
 * Read only the fields within `size`. */
#ifndef TESSERA_CS2_H
#define TESSERA_CS2_H

#include <stddef.h>
#include <stdint.h>

#define TESSERA_CS2_V1 "cs2.v1"

typedef struct TesseraCs2V1 {
    uint32_t size;
    void *(*create_interface)(const char *module, const char *version); /* NULL when none */
    uintptr_t (*module)(const char *name, size_t *size);                /* 0 when not loaded */
    int64_t (*console)(const char *command, uint32_t window_ms, char *out, size_t cap); /* -1: reason in out */
} TesseraCs2V1;

#endif
