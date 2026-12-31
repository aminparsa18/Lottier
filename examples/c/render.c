/* Renders one frame of a Lottie file to a PPM image with Lottier's C API (planning.md M8.3).
 *
 *   render <animation.json|.tgs|.lottie> <out.ppm> [frame] [size]
 *
 * Prints what the composition reports (size, frames, markers, unsupported features, warnings),
 * renders `frame` (default: the first) into a `size` x `size` buffer (default 256), and writes
 * it over white. External images are read from beside the animation by a resolver callback.
 * Uses only the C standard library besides liblottier. See README.md for building it. */

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "lottier.h"

/* Reads a whole file; NULL on failure. */
static uint8_t *read_file(const char *path, size_t *len) {
    FILE *f = fopen(path, "rb");
    if (!f) return NULL;
    uint8_t *buf = NULL;
    size_t cap = 0, n = 0;
    for (;;) {
        if (n == cap) {
            cap = cap ? cap * 2 : 1 << 16;
            uint8_t *grown = realloc(buf, cap);
            if (!grown) { free(buf); fclose(f); return NULL; }
            buf = grown;
        }
        size_t got = fread(buf + n, 1, cap - n, f);
        n += got;
        if (got == 0) break;
    }
    fclose(f);
    *len = n;
    return buf;
}

/* The animation's directory, for its external images. */
typedef struct { char dir[1024]; } images_dir;

/* Reads `dir`/`name` beside the animation. A real application decides here what may be
 * read; this example refuses names that climb out with "..". */
static bool resolve(void *user, const char *dir, const char *name, const uint8_t **data,
                    size_t *len) {
    const images_dir *base = user;
    if (strstr(dir, "..") || strstr(name, "..")) return false;
    char path[4096];
    snprintf(path, sizeof path, "%s%s%s", base->dir, dir, name);
    uint8_t *bytes = read_file(path, len);
    *data = bytes;
    return bytes != NULL;
}

/* Lottier has copied the bytes. */
static void release(void *user, const uint8_t *data, size_t len) {
    (void)user;
    (void)len;
    free((void *)data);
}

int main(int argc, char **argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <animation> <out.ppm> [frame] [size]\n", argv[0]);
        return 2;
    }
    int arg_size = argc > 4 ? atoi(argv[4]) : 256;
    if (arg_size <= 0 || arg_size > 8192) { fprintf(stderr, "bad size\n"); return 2; }
    uint32_t size = (uint32_t)arg_size;

    size_t len = 0;
    uint8_t *data = read_file(argv[1], &len);
    if (!data) { perror(argv[1]); return 1; }

    images_dir base = {""};
    const char *slash = strrchr(argv[1], '/');
    if (slash && (size_t)(slash - argv[1] + 1) < sizeof base.dir)
        memcpy(base.dir, argv[1], (size_t)(slash - argv[1] + 1));
    lottier_image_resolver images = {&base, resolve, release};

    lottier_composition *comp = NULL;
    lottier_error err;
    if (lottier_composition_load(data, len, NULL, &images, &comp, &err) != LOTTIER_OK) {
        /* The message names the byte offset (also in err.offset) and the JSON path. */
        fprintf(stderr, "%s: %s\n", argv[1], err.message);
        free(data);
        return 1;
    }
    free(data); /* Lottier keeps nothing of the caller's buffer. */

    printf("lottier %s\n", lottier_version());
    printf("%ux%u, %.0f frames at %.2f fps\n", lottier_composition_width(comp),
           lottier_composition_height(comp), lottier_composition_frame_count(comp),
           lottier_composition_frame_rate(comp));
    for (size_t i = 0; i < lottier_composition_marker_count(comp); i++) {
        lottier_marker m;
        if (lottier_composition_marker(comp, i, &m))
            printf("marker %s: frame %.0f, %.0f frames\n", m.name, m.start, m.duration);
    }
    for (size_t i = 0; i < lottier_composition_unsupported_count(comp); i++)
        printf("unsupported: %s\n", lottier_composition_unsupported(comp, i));
    for (size_t i = 0; i < lottier_composition_warning_count(comp); i++)
        printf("warning: %s\n", lottier_composition_warning(comp, i));

    float frame = argc > 3 ? (float)atof(argv[3]) : lottier_composition_in_point(comp);

    lottier_player *player = lottier_player_new(comp);
    lottier_composition_free(comp); /* the player keeps its own reference */
    size_t stride = (size_t)size * 4;
    uint8_t *pixels = malloc(stride * size);
    if (!pixels) { lottier_player_free(player); return 1; }
    lottier_rect dirty;
    lottier_status s = lottier_player_render(player, frame, pixels, size, size, stride,
                                             LOTTIER_PIXEL_FORMAT_RGBA8_PREMUL, &dirty, &err);
    lottier_player_free(player);
    if (s != LOTTIER_OK) {
        fprintf(stderr, "render: %s\n", err.message);
        free(pixels);
        return 1;
    }
    printf("frame %.2f: %ux%u, dirty %u,%u %ux%u\n", frame, size, size, dirty.x, dirty.y,
           dirty.width, dirty.height);

    FILE *out = fopen(argv[2], "wb");
    if (!out) { perror(argv[2]); free(pixels); return 1; }
    fprintf(out, "P6\n%u %u\n255\n", size, size);
    for (size_t i = 0; i < (size_t)size * size; i++) {
        /* Premultiplied colour over white: c + 255 * (1 - a). */
        const uint8_t *p = pixels + i * 4;
        uint8_t rgb[3];
        for (int c = 0; c < 3; c++) rgb[c] = (uint8_t)(p[c] + (255 - p[3]));
        fwrite(rgb, 1, 3, out);
    }
    fclose(out);
    free(pixels);
    return 0;
}
