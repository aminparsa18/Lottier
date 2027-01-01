/* Shared by the size programs: read a whole file into memory. Each program then does the same
 * thing through its engine's C API (load from memory, render one frame at 64x64, free), so the
 * linker keeps what an app playing an animation needs, and no more. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static uint8_t *read_file(const char *path, size_t *len) {
    FILE *f = fopen(path, "rb");
    if (!f) return NULL;
    fseek(f, 0, SEEK_END);
    long n = ftell(f);
    fseek(f, 0, SEEK_SET);
    uint8_t *data = n > 0 ? malloc((size_t)n + 1) : NULL;
    if (data && fread(data, 1, (size_t)n, f) == (size_t)n) {
        data[n] = 0; /* rlottie reads a C string */
        *len = (size_t)n;
    } else {
        free(data);
        data = NULL;
    }
    fclose(f);
    return data;
}

enum { SIDE = 64 };
static uint32_t pixels[SIDE * SIDE];
