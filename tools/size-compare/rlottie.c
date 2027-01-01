#include "common.h"
#include "rlottie_capi.h"

int main(int argc, char **argv) {
    size_t len = 0;
    uint8_t *data = argc > 1 ? read_file(argv[1], &len) : NULL;
    if (!data) return 1;
    Lottie_Animation *anim = lottie_animation_from_data((const char *)data, "size", "");
    if (!anim) return 1;
    lottie_animation_render(anim, 0, pixels, SIDE, SIDE, SIDE * 4);
    lottie_animation_destroy(anim);
    free(data);
    return 0;
}
