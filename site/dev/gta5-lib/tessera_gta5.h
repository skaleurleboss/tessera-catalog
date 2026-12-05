/* GTA V Enhanced for mods written in C or C++: the interface of gta5-lib, the library of the
 * official gta5-enhanced preset. The mod's manifest needs `requires = gta5-lib`.
 *
 *   const TesseraGta5V1 *gta = api->get_interface(TESSERA_GTA5_V1);
 *   gta->on_frame(my_frame, NULL);                 // my_frame(user) each frame, script thread
 *   uintptr_t h = gta->handler("PLAYER_PED_ID");   // in my_frame:
 *   uint64_t ret[3]; gta->call(h, NULL, 0, ret);   // ret[0]: the player's ped
 *
 * Runs on GTA V Enhanced 1.0.1158.16 only (story mode). Read only the fields within `size`.
 * In TESSERA_MOD_UNLOAD, call off_frame for every function added. */
#ifndef TESSERA_GTA5_H
#define TESSERA_GTA5_H

#include <stddef.h>
#include <stdint.h>

#define TESSERA_GTA5_V1 "gta5.v1"

typedef void (*TesseraGta5FrameFn)(void *user);

typedef struct TesseraGta5V1 {
    uint32_t size;
    const char *(*build)(void);                                  /* "1.0.1158.16" */
    int (*on_frame)(TesseraGta5FrameFn f, void *user);            /* 1 when added */
    int (*off_frame)(TesseraGta5FrameFn f, void *user);           /* 1 when it was there */
    uintptr_t (*handler)(const char *name);                       /* 0 when unknown */
    int (*call)(uintptr_t handler, const uint64_t *args, size_t nargs, uint64_t *ret); /* ret: 3 words; -1 outside on_frame */
    uint32_t (*joaat)(const char *name);
} TesseraGta5V1;

#endif
