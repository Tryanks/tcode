// C representations of the private types in apple/bridge.rs.
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>

typedef struct { const void *bytes; size_t len; } FjSlice;
typedef struct { FjSlice family; const void *descriptor; float axis_weight; } FjFaceRequest;
typedef struct { uint8_t tag[4]; uint32_t value; } FjFeature;
typedef struct { float width, ascent, descent; size_t glyphs; } FjMetrics;
typedef struct { int64_t utf16; float x; uint32_t edges; } FjCaret;
typedef struct { const void *font; float x, y; uint16_t glyph; } FjGlyph;
typedef struct { uint8_t *pixels; uint32_t width, height; float left, top; } FjBitmap;

typedef struct { uint32_t kind, texture, start, count; } FjBatch;
typedef struct { size_t offset; uint32_t texture, x, y, width, height, row_pitch; } FjUpload;
typedef struct {
    FjSlice clips, quads, masks, shadows, sprites, pixels;
    const FjBatch *batches;
    size_t batch_count;
    const void *const *textures;
    const FjUpload *uploads;
    size_t upload_count;
    uint32_t width, height;
    float scale, clear[4];
} FjFrame;
