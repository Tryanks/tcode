// Font smoothing, subpixel offsets and bitmap glyph placement follow Fuju.Apple
// (Copyright 2026 Tryanks, Apache-2.0).
#import <Foundation/Foundation.h>
#import <CoreText/CoreText.h>
#import <ImageIO/ImageIO.h>
#import <TargetConditionals.h>
#if TARGET_OS_OSX
#import <AppKit/AppKit.h>
#define SystemFont NSFont
#else
#import <UIKit/UIKit.h>
#define SystemFont UIFont
#endif

#include "bridge.h"

static NSString *string(FjSlice utf8) {
    return [[NSString alloc] initWithBytes:utf8.bytes length:utf8.len encoding:NSUTF8StringEncoding];
}

const void *fj_apple_descriptor(FjSlice bytes) {
    @autoreleasepool {
        NSData *data = [NSData dataWithBytes:bytes.bytes length:bytes.len];
        return CTFontManagerCreateFontDescriptorFromData((__bridge CFDataRef)data);
    }
}

static CTFontDescriptorRef requestedDescriptor(FjFaceRequest request, CGFloat w) {
    if (request.descriptor) {
        CTFontDescriptorRef base = request.descriptor;
        if (request.axis_weight > 0) {
            CTFontDescriptorRef weighted = CTFontDescriptorCreateCopyWithVariation(
                base, (__bridge CFNumberRef)@(0x77676874), request.axis_weight);
            if (weighted) return weighted;
        }
        return (CTFontDescriptorRef)CFRetain(base);
    }
    NSDictionary *attrs = @{
        (__bridge id)kCTFontFamilyNameAttribute: string(request.family),
        (__bridge id)kCTFontTraitsAttribute: @{(__bridge id)kCTFontWeightTrait: @(w)}
    };
    return CTFontDescriptorCreateWithAttributes((__bridge CFDictionaryRef)attrs);
}

static CTFontRef createFont(FjFaceRequest primary, FjSlice fallbacks, FjSlice features,
                            float size, uint16_t weight, bool italic) {
    static const CGFloat knots[] = {-0.8, -0.6, -0.4, 0, 0.23, 0.30, 0.40, 0.56, 0.62};
    CGFloat f = MIN(8., MAX(0., weight / 100. - 1.));
    int i = MIN((int)f, 7);
    CGFloat w = knots[i] + (knots[i+1] - knots[i]) * (f - i);
    CTFontRef font;
    if (!primary.family.len) {
        font = (__bridge_retained CTFontRef)[SystemFont systemFontOfSize:size weight:w];
    } else {
        CTFontDescriptorRef desc = requestedDescriptor(primary, w);
        font = CTFontCreateWithFontDescriptor(desc, size, NULL);
        CFRelease(desc);
    }
    if (italic) {
        CTFontRef slanted = CTFontCreateCopyWithSymbolicTraits(font, size, NULL,
                                                              kCTFontTraitItalic, kCTFontTraitItalic);
        if (slanted) {
            CFRelease(font);
            font = slanted;
        }
    }
    if (!fallbacks.len && !features.len) return font;
    NSMutableDictionary *attributes = [NSMutableDictionary dictionary];
    if (fallbacks.len) {
        const FjFaceRequest *requests = fallbacks.bytes;
        NSMutableArray *cascade = [NSMutableArray array];
        for (size_t j = 0; j < fallbacks.len / sizeof(*requests); ++j) {
            [cascade addObject:CFBridgingRelease(requestedDescriptor(requests[j], w))];
        }
        NSArray *system = CFBridgingRelease(CTFontCopyDefaultCascadeListForLanguages(font, NULL));
        if (system) [cascade addObjectsFromArray:system];
        attributes[(__bridge id)kCTFontCascadeListAttribute] = cascade;
    }
    if (features.len) {
        const FjFeature *tags = features.bytes;
        NSMutableArray *settings = [NSMutableArray array];
        for (size_t j = 0; j < features.len / sizeof(*tags); ++j) {
            NSString *tag = [[NSString alloc] initWithBytes:tags[j].tag length:4 encoding:NSASCIIStringEncoding];
            if (tag) [settings addObject:@{
                (__bridge id)kCTFontOpenTypeFeatureTag: tag,
                (__bridge id)kCTFontOpenTypeFeatureValue: @(tags[j].value)
            }];
        }
        attributes[(__bridge id)kCTFontFeatureSettingsAttribute] = settings;
    }
    CTFontDescriptorRef extra = CTFontDescriptorCreateWithAttributes((__bridge CFDictionaryRef)attributes);
    CTFontRef result = CTFontCreateCopyWithAttributes(font, size, NULL, extra);
    CFRelease(extra);
    if (!result) return font;
    CFRelease(font);
    return result;
}

const void *fj_apple_line(FjSlice text, FjFaceRequest primary, FjSlice fallbacks, FjSlice features,
                          float size, uint16_t weight, bool italic, FjMetrics *metrics) {
    @autoreleasepool {
        CTFontRef font = createFont(primary, fallbacks, features, size, weight, italic);
        NSDictionary *attrs = @{(__bridge id)kCTFontAttributeName: (__bridge id)font};
        NSAttributedString *value = [[NSAttributedString alloc] initWithString:string(text) attributes:attrs];
        CTLineRef line = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)value);
        CGFloat ascent = 0, descent = 0;
        metrics->width = CTLineGetTypographicBounds(line, &ascent, &descent, NULL);
        metrics->ascent = MAX(ascent, CTFontGetAscent(font));
        metrics->descent = MAX(descent, CTFontGetDescent(font));
        metrics->glyphs = CTLineGetGlyphCount(line);
        CFRelease(font);
        return line;
    }
}

static FjCaret *caretAt(FjCaret *indices, size_t n, CFIndex pos) {
    size_t lo = 0, hi = n;
    while (lo < hi) {
        size_t mid = lo + (hi - lo) / 2;
        if (indices[mid].utf16 < pos) lo = mid + 1;
        else hi = mid;
    }
    if (lo == n || indices[lo].utf16 != pos) return NULL;
    return &indices[lo];
}

void fj_apple_carets(const void *line, FjCaret *indices, size_t n) {
    if (n > 16) {
        CTLineEnumerateCaretOffsets(line, ^(double x, CFIndex unit, bool leading, bool *stop) {
            (void)stop;
            CFIndex pos = unit + (leading ? 0 : 1);
            FjCaret *caret = caretAt(indices, n, pos);
            if (!caret) return;
            if (caret->edges && caret->x != (float)x) caret->edges |= 4;
            caret->edges |= leading ? 1 : 2;
            caret->x = x;
        });
        CFArrayRef runs = CTLineGetGlyphRuns(line);
        for (CFIndex i = 0; i < CFArrayGetCount(runs); ++i) {
            CTRunRef run = CFArrayGetValueAtIndex(runs, i);
            if (!(CTRunGetStatus(run) & (kCTRunStatusRightToLeft | kCTRunStatusNonMonotonic))) continue;
            CFRange range = CTRunGetStringRange(run);
            FjCaret *start = caretAt(indices, n, range.location);
            FjCaret *end = caretAt(indices, n, range.location + range.length);
            if (start) start->edges = 0;
            if (end) end->edges = 0;
        }
    }
    for (size_t i = 0; i < n; ++i) {
        if (indices[i].edges != 3)
            indices[i].x = CTLineGetOffsetForStringIndex(line, indices[i].utf16, NULL);
    }
}

void fj_apple_glyphs(const void *line, FjGlyph *output) {
    CFArrayRef runs = CTLineGetGlyphRuns(line);
    for (CFIndex i = 0; i < CFArrayGetCount(runs); ++i) {
        CTRunRef run = CFArrayGetValueAtIndex(runs, i);
        CTFontRef font = CFDictionaryGetValue(CTRunGetAttributes(run), kCTFontAttributeName);
        const CGGlyph *glyphs = CTRunGetGlyphsPtr(run);
        const CGPoint *positions = CTRunGetPositionsPtr(run);
        for (CFIndex j = 0; j < CTRunGetGlyphCount(run); ++j) {
            CGGlyph g;
            CGPoint p;
            if (glyphs) g = glyphs[j];
            else CTRunGetGlyphs(run, CFRangeMake(j, 1), &g);
            if (positions) p = positions[j];
            else CTRunGetPositions(run, CFRangeMake(j, 1), &p);
            *output++ = (FjGlyph){font, p.x, -p.y, g};
        }
    }
}

static bool hasTable(CTFontRef font, CTFontTableTag tag) {
    CFDataRef table = CTFontCopyTable(font, tag, kCTFontTableOptionNoOptions);
    if (!table) return false;
    CFRelease(table);
    return true;
}

const void *fj_apple_svg_face(FjSlice sample, uint16_t weight, bool italic, float size,
                              FjMetrics *metrics, char *name, size_t capacity) {
    @autoreleasepool {
        CTFontRef base = createFont((FjFaceRequest){0}, (FjSlice){0}, (FjSlice){0}, size, weight, italic);
        if (!base) return NULL;
        NSString *text = string(sample);
        CTFontRef face = CTFontCreateForString(base, (__bridge CFStringRef)text,
                                              CFRangeMake(0, text.length));
        CFRelease(base);
        if (!face) return NULL;
        NSString *ps = CFBridgingRelease(CTFontCopyPostScriptName(face));
        if (![ps getCString:name maxLength:capacity encoding:NSUTF8StringEncoding]) {
            CFRelease(face);
            return NULL;
        }
        metrics->ascent = CTFontGetAscent(face);
        metrics->descent = CTFontGetDescent(face);
        return face;
    }
}

double fj_apple_svg_outline(const void *raw, FjSlice text, void *context,
                            void (*append)(void *, uint32_t, const CGPoint *)) {
    CTFontRef face = raw;
    CGGlyph glyphs[2] = {0};
    if (text.len != sizeof(UniChar) && text.len != 2 * sizeof(UniChar)) return 0;
    if (!CTFontGetGlyphsForCharacters(face, text.bytes, glyphs, text.len / sizeof(UniChar)) ||
        !glyphs[0]) return 0;
    CGPathRef path = CTFontCreatePathForGlyph(face, glyphs[0], NULL);
    if (!path) return 0;
    CGPathApplyWithBlock(path, ^(const CGPathElement *element) {
        append(context, element->type, element->points);
    });
    CGPathRelease(path);
    return CTFontGetAdvancesForGlyphs(face, kCTFontOrientationHorizontal, glyphs, NULL, 1);
}

uint8_t fj_apple_font_flags(const void *raw) {
    CTFontRef font = raw;
    if (!(CTFontGetSymbolicTraits(font) & kCTFontTraitColorGlyphs)) return 0;
    return 1 | (hasTable(font, 'sbix') ? 2 : 0);
}

bool fj_apple_smoothing(void) {
#if TARGET_OS_OSX
    CFPropertyListRef value = CFPreferencesCopyAppValue(CFSTR("AppleFontSmoothing"),
                                                        kCFPreferencesAnyApplication);
    int smoothing = 1;
    if (value) {
        if (CFGetTypeID(value) == CFNumberGetTypeID()) {
            CFNumberGetValue(value, kCFNumberIntType, &smoothing);
        }
        CFRelease(value);
    }
    return smoothing != 0;
#else
    return false;
#endif
}

static CGContextRef bitmap(FjBitmap out, bool color) {
    if (!color) {
        return CGBitmapContextCreate(out.pixels, out.width, out.height, 8,
                                     out.width, NULL, (CGBitmapInfo)kCGImageAlphaOnly);
    }
    CGColorSpaceRef cs = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef context = CGBitmapContextCreate(out.pixels, out.width, out.height, 8,
                                                 4 * out.width, cs,
                                                 kCGBitmapByteOrder32Big | kCGImageAlphaPremultipliedLast);
    CGColorSpaceRelease(cs);
    return context;
}

bool fj_apple_raster(const void *raw, uint16_t glyph, uint8_t flags, float scale, float sx,
                     float sy, bool smooth, uint32_t ink, FjBitmap *out) {
    CTFontRef font = raw;
    CGRect r;
    CTFontGetBoundingRectsForGlyphs(font, kCTFontOrientationHorizontal, &glyph, &r, 1);
    if (CGRectIsEmpty(r)) return true;
    double x = r.origin.x * scale + sx, y = r.origin.y * scale - sy;
    double w = r.size.width * scale, h = r.size.height * scale;
    double dx = 0., dy = 0.;
    bool color = (flags & 1) != 0;
    if (flags & 2) {
        dx = round(x) - x;
        dy = round(y) - y;
        x += dx;
        y += dy;
        sx += dx;
        sy -= dy;
        dx += (round(w) - w) * 0.5;
        dy += (round(h) - h) * 0.5;
    } else if (sy == 0) {
        sy = 1. / 256.;
    }
    double left = floor(x)-3, bottom = floor(y)-3;
    double width = ceil(x+w)+3-left, height = ceil(y+h)+3-bottom;
    if (!(width > 0 && width <= 8192 && height > 0 && height <= 8192)) return false;
    out->width = (uint32_t)width;
    out->height = (uint32_t)height;
    out->left = left - dx;
    out->top = -(bottom + height - dy);
    out->pixels = calloc((size_t)out->width * out->height, color ? 4 : 1);
    if (!out->pixels) return false;
    CGContextRef ctx = bitmap(*out, color);
    if (!ctx) return false;
    CGContextSetAllowsFontSmoothing(ctx, smooth);
    CGContextSetShouldSmoothFonts(ctx, smooth);
    CGContextSetAllowsFontSubpixelPositioning(ctx, true);
    CGContextSetShouldSubpixelPositionFonts(ctx, true);
    CGContextSetAllowsFontSubpixelQuantization(ctx, false);
    CGContextSetShouldSubpixelQuantizeFonts(ctx, false);
    if (color) {
        CGContextSetRGBFillColor(ctx, (ink >> 16) / 255., (ink >> 8 & 255) / 255.,
                                (ink & 255) / 255., 1);
    } else {
        CGContextSetGrayFillColor(ctx, pow(ink / 4., 1. / 1.8), 1);
    }
    CGContextScaleCTM(ctx, scale, scale);
    CGPoint point = CGPointMake((sx - left) / scale, (-sy - bottom) / scale);
    CTFontDrawGlyphs(font, &glyph, &point, 1, ctx);
    CGContextRelease(ctx);
    return true;
}

bool fj_apple_decode(FjSlice input, FjBitmap *out) {
    @autoreleasepool {
        if (!input.len) return false;
        NSData *data = [NSData dataWithBytesNoCopy:(void *)input.bytes length:input.len freeWhenDone:NO];
        CGImageSourceRef source = CGImageSourceCreateWithData((__bridge CFDataRef)data, NULL);
        if (!source) return false;
        NSDictionary *meta = CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(source, 0, NULL));
        NSUInteger w = [meta[(__bridge id)kCGImagePropertyPixelWidth] unsignedIntegerValue];
        NSUInteger h = [meta[(__bridge id)kCGImagePropertyPixelHeight] unsignedIntegerValue];
        CGImageRef image = NULL;
        if (w && h && w <= 16384 && h <= 16384 && w*h <= 64*1024*1024) {
            NSDictionary *options = @{
                (__bridge id)kCGImageSourceCreateThumbnailFromImageAlways: @YES,
                (__bridge id)kCGImageSourceCreateThumbnailWithTransform: @YES,
                (__bridge id)kCGImageSourceThumbnailMaxPixelSize: @(MAX(w,h))
            };
            image = CGImageSourceCreateThumbnailAtIndex(source, 0, (__bridge CFDictionaryRef)options);
        }
        CFRelease(source);
        if (!image) return false;
        w = CGImageGetWidth(image);
        h = CGImageGetHeight(image);
        if (!w || !h || w > 16384 || h > 16384 || w*h > 64*1024*1024) {
            CGImageRelease(image);
            return false;
        }
        *out = (FjBitmap){calloc(w*h, 4), (uint32_t)w, (uint32_t)h, 0, 0};
        CGContextRef ctx = out->pixels ? bitmap(*out, true) : NULL;
        if (ctx) {
            CGContextSetBlendMode(ctx, kCGBlendModeCopy);
            CGContextDrawImage(ctx, CGRectMake(0, 0, w, h), image);
            CGContextRelease(ctx);
        }
        CGImageRelease(image);
        return ctx != NULL;
    }
}
