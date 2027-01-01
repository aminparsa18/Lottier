#include "common.h"
#include "tlottie.h"

int main(int argc, char **argv) {
    size_t len = 0;
    uint8_t *data = argc > 1 ? read_file(argv[1], &len) : NULL;
    if (!data) return 1;
    TLottieInstance *anim = tlottie_new(data, len);
    if (!anim) return 1;
    int32_t status = tlottie_render(anim, 0.0f, SIDE, SIDE, pixels, SIDE * SIDE, 1);
    tlottie_drop(anim);
    free(data);
    return status == 0 ? 0 : 1;
}
