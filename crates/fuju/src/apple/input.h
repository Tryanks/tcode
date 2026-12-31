#pragma once
#include <stdint.h>
#include <stddef.h>

typedef struct {
    const uint8_t *text;
    size_t len, anchor, cursor, from, to;
} FjInputBuffer;

typedef void (*FjInputChanged)(const void *, int64_t, const FjInputBuffer *);
