/* Lottier C API: a Lottie animation renderer (https://github.com/aminparsa18/Lottier).
 * MIT licence. Made by cbindgen from crates/lottier-capi/src; do not edit by hand.
 *
 * Handles are made by Lottier and freed by their _free function (NULL is accepted). Calls that
 * can fail return a lottier_status and fill an optional lottier_error the caller owns; there is
 * no global state. A lottier_composition may be shared between threads; a lottier_player is
 * used by one thread at a time. Strings are UTF-8 and owned by the handle they came from. */

#ifndef LOTTIER_H
#define LOTTIER_H

#include <stdarg.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>

// Size of `lottier_error.message`, its terminating NUL included.
#define LOTTIER_ERROR_MESSAGE_SIZE 512

// What a call did.
typedef enum lottier_status {
  // It succeeded.
  LOTTIER_OK = 0,
  // A pointer that must not be NULL was NULL.
  LOTTIER_NULL_ARGUMENT = 1,
  // An argument is out of range: an unknown limit or pixel format, a value too large for
  // its limit, a buffer size that overflows, or a string that is not UTF-8.
  LOTTIER_INVALID_ARGUMENT = 2,
  // The file could not be read: damaged, not a Lottie animation, or over a limit. The
  // error's message says what and where.
  LOTTIER_FORMAT_ERROR = 3,
  // The pixel buffer does not fit its width, height and stride.
  LOTTIER_SURFACE_ERROR = 4,
  // The dotLottie archive has no animation with that id.
  LOTTIER_NOT_FOUND = 5,
} lottier_status;

// A parsed animation, compiled for rendering. Immutable: any number of players and threads
// may use it at once.
typedef struct lottier_composition lottier_composition;

// A dotLottie archive, read and checked, with a copy of its bytes.
typedef struct lottier_dotlottie lottier_dotlottie;

// Limits for loading files, made by `lottier_load_options_new` with the defaults.
typedef struct lottier_load_options lottier_load_options;

// One playback of a composition, with every buffer rendering needs. Use it from one thread at
// a time.
typedef struct lottier_player lottier_player;

// A limit on what a file may hold: one of the `LOTTIER_LIMIT_` values, each a field of
// Rust's `LoadOptions` with the same default.
typedef uint32_t lottier_limit;

// Gives Lottier the bytes of an external image: an image asset whose file is named, not
// embedded. Called while a composition loads, once per image an image layer uses, with the
// asset's `u` (a directory, often empty) and `p` (a file name), both NUL-terminated UTF-8.
// Return true and set `*data` and `*len` to provide the file's bytes (PNG, JPEG or WebP),
// or false to leave the image out (it then draws nothing, with a warning). The bytes must stay
// valid until Lottier has copied them, before `resolve` returns to it: then `release`, if not
// NULL, is called with them. Lottier never opens files: what may be read is the caller's
// decision.
typedef bool (*lottier_resolve_fn)(void *user,
                                   const char *dir,
                                   const char *name,
                                   const uint8_t **data,
                                   size_t *len);

// Called after Lottier has copied bytes that `resolve` provided.
typedef void (*lottier_release_fn)(void *user, const uint8_t *data, size_t len);

// Where external images come from (see `lottier_resolve_fn`).
typedef struct lottier_image_resolver {
  // Passed back to both functions.
  void *user;
  // Provides an image's bytes; NULL leaves every external image out.
  lottier_resolve_fn resolve;
  // Releases what `resolve` provided; may be NULL.
  lottier_release_fn release;
} lottier_image_resolver;

// Why a call failed, written by the call into the caller's own memory.
typedef struct lottier_error {
  // The status the call returned.
  enum lottier_status status;
  // Whether `offset` is known.
  bool has_offset;
  // The byte offset in the input where the problem was found (for a file in a container:
  // in the container for a damaged container, else in the JSON taken out of it).
  uint64_t offset;
  // What went wrong, in English, with the JSON path when there is one; UTF-8, cut to fit,
  // always NUL-terminated.
  char message[LOTTIER_ERROR_MESSAGE_SIZE];
} lottier_error;

// A named segment of an animation.
typedef struct lottier_marker {
  // Its name, owned by the composition.
  const char *name;
  // First frame.
  float start;
  // Length in frames.
  float duration;
} lottier_marker;

// How a pixel buffer stores its pixels: one of the `LOTTIER_PIXEL_FORMAT_` values.
typedef uint32_t lottier_pixel_format;

// A rectangle of whole pixels: columns `x .. x + width`, rows `y .. y + height`.
typedef struct lottier_rect {
  // Left column.
  uint32_t x;
  // Top row.
  uint32_t y;
  // Width; 0 when empty.
  uint32_t width;
  // Height; 0 when empty.
  uint32_t height;
} lottier_rect;

// 4 bytes per pixel, R, G, B, A, colour premultiplied by alpha.
#define LOTTIER_PIXEL_FORMAT_RGBA8_PREMUL 0

// 4 bytes per pixel, B, G, R, A, colour premultiplied by alpha (rlottie's and Windows'
// layout on little-endian machines).
#define LOTTIER_PIXEL_FORMAT_BGRA8_PREMUL 1

// Largest input accepted, in bytes. Default 64 MiB.
#define LOTTIER_LIMIT_INPUT_BYTES 0

// Most bytes a container (`.tgs`, dotLottie) may decompress to, checked while
// decompressing. Default 64 MiB.
#define LOTTIER_LIMIT_DECOMPRESSED_BYTES 1

// Most entries in a dotLottie archive's directory. Default 10 000.
#define LOTTIER_LIMIT_ARCHIVE_ENTRIES 2

// Most image pixels decoded for one composition, over all its images, checked against
// each header before decoding. Default 32 Mi (128 MiB of pixels).
#define LOTTIER_LIMIT_IMAGE_PIXELS 3

// Most layers, counting every precomposition's layers. Default 10 000.
#define LOTTIER_LIMIT_LAYERS 4

// Most shape items, counting every group's children and glyph outlines. Default 200 000.
#define LOTTIER_LIMIT_SHAPES 5

// Most keyframes over all properties. Default 1 000 000.
#define LOTTIER_LIMIT_KEYFRAMES 6

// Most bezier vertices over all paths, masks and keyframes. Default 2 000 000.
#define LOTTIER_LIMIT_PATH_POINTS 7

// Most masks over all layers. Default 10 000.
#define LOTTIER_LIMIT_MASKS 8

// Most effects and effect parameters over all layers. Default 50 000.
#define LOTTIER_LIMIT_EFFECTS 9

// Deepest chain of precompositions inside precompositions. Default 32.
#define LOTTIER_LIMIT_PRECOMP_DEPTH 10

// Most layer instances once every precomposition is expanded (one used twice counts
// twice). Default 200 000.
#define LOTTIER_LIMIT_PRECOMP_INSTANCES 11

// Deepest nesting of shape groups (and effect parameter groups). Default 64; JSON nested
// beyond 128 levels is rejected whatever this is.
#define LOTTIER_LIMIT_NESTING_DEPTH 12

// Largest canvas width or height. Default 16 384.
#define LOTTIER_LIMIT_CANVAS_SIZE 13

// Most repeater copies, compounded through nested and stacked repeaters. Default 10 000.
#define LOTTIER_LIMIT_REPEATER_COPIES 14

// Most entries in one stroke's dash pattern. Default 64.
#define LOTTIER_LIMIT_DASH_SEGMENTS 15

// Most stops in one gradient value. Default 1 024.
#define LOTTIER_LIMIT_GRADIENT_STOPS 16

// Most points of one star or polygon. Default 10 000.
#define LOTTIER_LIMIT_POLYSTAR_POINTS 17

// Most dashes one stroke draws in a frame; a pattern that would make more is drawn as a
// solid line. Checked while rendering, not loading. Default 100 000.
#define LOTTIER_LIMIT_DASHES 18

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

// The library's version, such as `"0.1.0"`; a static string.
const char *lottier_version(void);

// Load options with the default limits. Free with `lottier_load_options_free`.
struct lottier_load_options *lottier_load_options_new(void);

// Frees load options; NULL does nothing.
//
// # Safety
// `options` is NULL or from `lottier_load_options_new`, and not used afterwards.
void lottier_load_options_free(struct lottier_load_options *options);

// Sets a limit (a `LOTTIER_LIMIT_` value). `LOTTIER_INVALID_ARGUMENT` for an unknown limit
// or a value larger than the limit can hold.
//
// # Safety
// `options` is NULL or a live `lottier_load_options`, not used by another thread meanwhile.
enum lottier_status lottier_load_options_set(struct lottier_load_options *options,
                                             lottier_limit limit,
                                             uint64_t value);

// Reads a limit into `*value`. `LOTTIER_INVALID_ARGUMENT` for an unknown limit.
//
// # Safety
// `options` is NULL or a live `lottier_load_options`; `value` is NULL or valid for writing a
// `uint64_t`.
enum lottier_status lottier_load_options_get(const struct lottier_load_options *options,
                                             lottier_limit limit,
                                             uint64_t *value);

// Loads a Lottie file from `len` bytes at `data`: JSON, a Telegram `.tgs` sticker, or a
// dotLottie archive's initial animation, told apart by their first bytes. `options` NULL means
// the default limits; `images` NULL leaves external images out. On success `*out` is a new
// composition (free it with `lottier_composition_free`); on failure it is NULL and `error`,
// if not NULL, says why.
//
// # Safety
// `data` is valid for reading `len` bytes (or `len` is 0); `options` is NULL or a live
// `lottier_load_options`; `images` is NULL or points to a `lottier_image_resolver` whose
// functions follow its contract; `out` is valid for writing a pointer; `error` is NULL or
// valid for writing a `lottier_error`.
enum lottier_status lottier_composition_load(const uint8_t *data,
                                             size_t len,
                                             const struct lottier_load_options *options,
                                             const struct lottier_image_resolver *images,
                                             struct lottier_composition **out,
                                             struct lottier_error *error);

// Frees a composition; NULL does nothing. Players made from it keep working.
//
// # Safety
// `comp` is NULL or from Lottier, and not used afterwards.
void lottier_composition_free(struct lottier_composition *comp);

// Width of the composition in its own units (pixels at 100%); 0 for NULL.
//
// # Safety
// `c` is NULL or a live composition.
uint32_t lottier_composition_width(const struct lottier_composition *c);

// Height of the composition; 0 for NULL.
//
// # Safety
// `c` is NULL or a live composition.
uint32_t lottier_composition_height(const struct lottier_composition *c);

// Frames per second; 0 for NULL.
//
// # Safety
// `c` is NULL or a live composition.
float lottier_composition_frame_rate(const struct lottier_composition *c);

// The first frame (`ip`); 0 for NULL.
//
// # Safety
// `c` is NULL or a live composition.
float lottier_composition_in_point(const struct lottier_composition *c);

// The frame where the animation ends (`op`); the last frame shown is before it. 0 for NULL.
//
// # Safety
// `c` is NULL or a live composition.
float lottier_composition_out_point(const struct lottier_composition *c);

// Number of frames, out point minus in point; 0 for NULL.
//
// # Safety
// `c` is NULL or a live composition.
float lottier_composition_frame_count(const struct lottier_composition *c);

// Number of markers (named segments); 0 for NULL.
//
// # Safety
// `c` is NULL or a live composition.
size_t lottier_composition_marker_count(const struct lottier_composition *c);

// Writes marker `index` (in file order) to `*out`; false when there is none or an argument is
// NULL. Its name lives as long as the composition.
//
// # Safety
// `c` is NULL or a live composition; `out` is NULL or valid for writing a `lottier_marker`.
bool lottier_composition_marker(const struct lottier_composition *c,
                                size_t index,
                                struct lottier_marker *out);

// Number of features the file uses that Lottier cannot render; 0 for NULL.
//
// # Safety
// `c` is NULL or a live composition.
size_t lottier_composition_unsupported_count(const struct lottier_composition *c);

// The name of unsupported feature `index`, such as `"text-layer"`; NULL past the end.
//
// # Safety
// `c` is NULL or a live composition.
const char *lottier_composition_unsupported(const struct lottier_composition *c, size_t index);

// Number of warnings (recoverable problems in the file); 0 for NULL.
//
// # Safety
// `c` is NULL or a live composition.
size_t lottier_composition_warning_count(const struct lottier_composition *c);

// Warning `index` in English, with the JSON path of its first occurrence; NULL past the end.
//
// # Safety
// `c` is NULL or a live composition.
const char *lottier_composition_warning(const struct lottier_composition *c, size_t index);

// Reads a dotLottie archive from `len` bytes at `data`, keeping a copy of them. On success
// `*out` is a new handle (free it with `lottier_dotlottie_free`); on failure it is NULL and
// `error`, if not NULL, says why.
//
// # Safety
// As `lottier_composition_load`.
enum lottier_status lottier_dotlottie_read(const uint8_t *data,
                                           size_t len,
                                           const struct lottier_load_options *options,
                                           struct lottier_dotlottie **out,
                                           struct lottier_error *error);

// Frees a dotLottie handle; NULL does nothing. Compositions loaded from it keep working.
//
// # Safety
// `d` is NULL or from Lottier, and not used afterwards.
void lottier_dotlottie_free(struct lottier_dotlottie *d);

// Number of animations in the archive's manifest; 0 for NULL.
//
// # Safety
// `d` is NULL or a live dotLottie handle.
size_t lottier_dotlottie_animation_count(const struct lottier_dotlottie *d);

// The id of animation `index`, in manifest order; NULL past the end.
//
// # Safety
// `d` is NULL or a live dotLottie handle.
const char *lottier_dotlottie_animation_id(const struct lottier_dotlottie *d, size_t index);

// The id of the animation to show first (the manifest's choice, else the first); NULL for a
// NULL handle.
//
// # Safety
// `d` is NULL or a live dotLottie handle.
const char *lottier_dotlottie_initial_id(const struct lottier_dotlottie *d);

// Loads animation `id` of the archive, with the limits it was read with. `LOTTIER_NOT_FOUND`
// when the archive has no such animation.
//
// # Safety
// `d` is NULL or a live dotLottie handle; `id` is NULL or a NUL-terminated string; `out` and
// `error` as for `lottier_composition_load`.
enum lottier_status lottier_dotlottie_load(const struct lottier_dotlottie *d,
                                           const char *id,
                                           struct lottier_composition **out,
                                           struct lottier_error *error);

// A player for `comp`, or NULL when `comp` is NULL. It holds its own reference: `comp` may be
// freed first. Free it with `lottier_player_free`.
//
// # Safety
// `comp` is NULL or a live composition.
struct lottier_player *lottier_player_new(const struct lottier_composition *comp);

// Frees a player; NULL does nothing.
//
// # Safety
// `player` is NULL or from Lottier, and not used afterwards.
void lottier_player_free(struct lottier_player *player);

// Renders `frame` (composition frames; fractions allowed) into the caller's pixels, replacing
// them: `height` rows of `width` pixels, each row starting `stride` bytes after the one
// before, in `format` (a `LOTTIER_PIXEL_FORMAT_` value). The composition is fitted to the
// buffer, keeping its aspect ratio and centred; the margins are transparent.
//
// `dirty`, if not NULL, receives the rectangle outside which every pixel is as this player's
// previous frame left it (the whole buffer for a first frame, or after the size or format
// changes), so a caller that keeps the last frame need update only that part. Once a player
// has rendered a frame, rendering another allocates no memory.
//
// # Safety
// `player` is NULL or a live player used by no other thread meanwhile; `pixels` is valid for
// reading and writing `stride * height` bytes, used by nothing else during the call; `dirty`
// is NULL or valid for writing a `lottier_rect`; `error` is NULL or valid for writing a
// `lottier_error`.
enum lottier_status lottier_player_render(struct lottier_player *player,
                                          float frame,
                                          uint8_t *pixels,
                                          uint32_t width,
                                          uint32_t height,
                                          size_t stride,
                                          lottier_pixel_format format,
                                          struct lottier_rect *dirty,
                                          struct lottier_error *error);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* LOTTIER_H */
