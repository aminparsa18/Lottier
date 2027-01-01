/* The baseline: the same file reading and buffer, no engine. */
#include "common.h"

int main(int argc, char **argv) {
    size_t len = 0;
    uint8_t *data = argc > 1 ? read_file(argv[1], &len) : NULL;
    pixels[0] = (uint32_t)len;
    free(data);
    return data ? (int)pixels[0] & 1 : 1;
}
