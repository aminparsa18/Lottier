#include "common.h"
#include "lottier.h"

int main(int argc, char **argv) {
    size_t len = 0;
    uint8_t *data = argc > 1 ? read_file(argv[1], &len) : NULL;
    if (!data) return 1;
    lottier_composition *comp = NULL;
    if (lottier_composition_load(data, len, NULL, NULL, &comp, NULL) != LOTTIER_OK) return 1;
    lottier_player *player = lottier_player_new(comp);
    int ok = lottier_player_render(player, 0.0f, (uint8_t *)pixels, SIDE, SIDE, SIDE * 4,
                                   LOTTIER_PIXEL_FORMAT_RGBA8_PREMUL, NULL, NULL) == LOTTIER_OK;
    lottier_player_free(player);
    lottier_composition_free(comp);
    free(data);
    return ok ? 0 : 1;
}
