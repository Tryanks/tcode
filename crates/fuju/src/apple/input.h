#pragma once
#include <stdbool.h>
#include <stdint.h>
#include <stddef.h>

typedef struct {
    const uint8_t *text;
    size_t len, anchor, cursor, from, to;
} FjInputBuffer;

typedef void (*FjInputChanged)(const void *, int64_t, const FjInputBuffer *);
typedef bool (*FjInputRect)(const void *, size_t, size_t, float *, size_t *);
typedef size_t (*FjInputIndex)(const void *, float, float);
