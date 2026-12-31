// Only Metal object lifetimes, command encoding and layer attachment cross
// this bridge. Rust owns the frame's instance arrays and atlas layout.
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#import <TargetConditionals.h>
#if TARGET_OS_OSX
#import <AppKit/AppKit.h>
#else
#import <UIKit/UIKit.h>
#endif
#include "bridge.h"

enum { Slots = 3 };
typedef struct {
    float viewport[2];
    uint32_t clipCount;
    float contrast, origin[2], reserved[2], gamma[4];
} Uniforms;
_Static_assert(sizeof(Uniforms) == 48, "scene.metal: Uniforms");
_Static_assert(sizeof(FjBatch) == 16, "instances.rs: Batch");

@interface FjMetalRenderer : NSObject {
@public
    CAMetalLayer *layer;
    id<MTLDevice> device;
    id<MTLCommandQueue> queue;
    id<MTLRenderPipelineState> pipelines[5];
    id<MTLBuffer> buffers[Slots];
    size_t used[Slots];
    dispatch_semaphore_t ready[Slots];
    unsigned next;
}
@end

@implementation FjMetalRenderer
- (void)dealloc {
    [layer removeFromSuperlayer];
}
@end

static id<MTLRenderPipelineState> pipeline(id<MTLDevice> device, id<MTLLibrary> library,
                                          NSString *name, NSError **error) {
    MTLRenderPipelineDescriptor *state = [MTLRenderPipelineDescriptor new];
    state.label = name;
    state.vertexFunction = [library newFunctionWithName:[name stringByAppendingString:@"_vertex"]];
    state.fragmentFunction = [library newFunctionWithName:[name stringByAppendingString:@"_fragment"]];
    if (!state.vertexFunction || !state.fragmentFunction) return nil;
    MTLRenderPipelineColorAttachmentDescriptor *target = state.colorAttachments[0];
    target.pixelFormat = MTLPixelFormatBGRA8Unorm;
    target.blendingEnabled = YES;
    target.sourceRGBBlendFactor = target.sourceAlphaBlendFactor = MTLBlendFactorOne;
    target.destinationRGBBlendFactor = target.destinationAlphaBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
    return [device newRenderPipelineStateWithDescriptor:state error:error];
}

void *fj_metal_create(void *view, FjSlice shader, char *error, size_t capacity) {
    @autoreleasepool {
        FjMetalRenderer *ctx = [FjMetalRenderer new];
        ctx->device = MTLCreateSystemDefaultDevice();
        ctx->queue = [ctx->device newCommandQueue];
        if (!ctx->queue) {
            snprintf(error, capacity, "Metal device or command queue unavailable");
            return NULL;
        }
        NSError *err = nil;
        NSString *source = [[NSString alloc] initWithBytes:shader.bytes length:shader.len
                                                  encoding:NSUTF8StringEncoding];
        id<MTLLibrary> library = [ctx->device newLibraryWithSource:source options:nil error:&err];
        NSString *names[] = {@"quad", @"mono_sprite", @"shadow", nil, @"poly_sprite"};
        for (int i = 0; i < 5; i++) {
            if (!names[i]) continue;
            if (library) ctx->pipelines[i] = pipeline(ctx->device, library, names[i], &err);
            if (!ctx->pipelines[i]) {
                snprintf(error, capacity, "%s", err.localizedDescription.UTF8String ?: "Metal pipeline unavailable");
                return NULL;
            }
        }
        for (int i = 0; i < Slots; ++i) ctx->ready[i] = dispatch_semaphore_create(1);
        if (view) {
#if TARGET_OS_OSX
            NSView *host = (__bridge NSView *)view;
            host.wantsLayer = YES;
#else
            UIView *host = (__bridge UIView *)view;
#endif
            CAMetalLayer *layer = [CAMetalLayer layer];
            layer.device = ctx->device;
            layer.pixelFormat = MTLPixelFormatBGRA8Unorm;
            layer.opaque = NO;
            layer.framebufferOnly = YES;
            layer.frame = host.layer.bounds;
            [host.layer insertSublayer:layer atIndex:0];
            ctx->layer = layer;
        }
        return (__bridge_retained void *)ctx;
    }
}

void *fj_metal_texture(void *raw, uint32_t width, uint32_t height, bool color) {
    @autoreleasepool {
        FjMetalRenderer *ctx = (__bridge FjMetalRenderer *)raw;
        MTLPixelFormat format = color ? MTLPixelFormatRGBA8Unorm : MTLPixelFormatR8Unorm;
        MTLTextureDescriptor *spec = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:format
                                          width:width height:height mipmapped:NO];
        spec.storageMode = MTLStorageModePrivate;
        spec.usage = MTLTextureUsageShaderRead;
        return (__bridge_retained void *)[ctx->device newTextureWithDescriptor:spec];
    }
}

void fj_metal_release(void *value) {
    @autoreleasepool {
        __unused id held = (__bridge_transfer id)value;
    }
}

static size_t aligned(size_t len) { return (len + 255) & ~(size_t)255; }

// Each slot holds its own prior bytes. A clean span in the previous
// presentation may be stale in this slot. Compare the actual storage only
// after the semaphore has released it, and never read newly allocated bytes.
static void update(uint8_t *buffer, size_t used, size_t offset, FjSlice span) {
    const uint8_t *src = span.bytes;
    for (size_t at = 0; at < span.len; at += 4096) {
        size_t len = MIN(4096, span.len - at);
        uint8_t *dst = buffer + offset + at;
        if (offset + at + len > used || memcmp(dst, src + at, len))
            memcpy(dst, src + at, len);
    }
}

static id<MTLTexture> targetTexture(id<MTLDevice> device, const FjFrame *f) {
    MTLTextureDescriptor *spec = [MTLTextureDescriptor
        texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm width:f->width height:f->height mipmapped:NO];
    spec.usage = MTLTextureUsageRenderTarget;
    spec.storageMode = MTLStorageModePrivate;
    return [device newTextureWithDescriptor:spec];
}

static void draw(id<MTLRenderCommandEncoder> encoder, FjMetalRenderer *ctx,
                 id<MTLBuffer> buffer, const FjFrame *f, const size_t offsets[]) {
    const size_t strides[] = {96, 64, 112, 0, 96};
    Uniforms uniforms = { .viewport = {f->width, f->height}, .clipCount = (uint32_t)(f->clips.len / 128) };
    [encoder setVertexBytes:&uniforms length:sizeof(uniforms) atIndex:2];
    [encoder setFragmentBytes:&uniforms length:sizeof(uniforms) atIndex:2];
    [encoder setVertexBuffer:buffer offset:0 atIndex:1];
    [encoder setFragmentBuffer:buffer offset:0 atIndex:1];
    uint32_t previous = UINT32_MAX;
    for (size_t i = 0; i < f->batch_count; ++i) {
        FjBatch batch = f->batches[i];
        if (previous != batch.kind) {
            [encoder setRenderPipelineState:ctx->pipelines[batch.kind]];
            previous = batch.kind;
        }
        size_t offset = offsets[batch.kind] + strides[batch.kind] * batch.start;
        [encoder setVertexBuffer:buffer offset:offset atIndex:0];
        [encoder setFragmentBuffer:buffer offset:offset atIndex:0];
        if (batch.kind == 1 || batch.kind == 4) {
            [encoder setFragmentTexture:(__bridge id<MTLTexture>)f->textures[batch.texture] atIndex:0];
        }
        [encoder drawPrimitives:MTLPrimitiveTypeTriangleStrip vertexStart:0 vertexCount:4 instanceCount:batch.count];
    }
}

bool fj_metal_submit(void *raw, const FjFrame *f, uint8_t *readback, void *overlay) {
    @autoreleasepool {
        FjMetalRenderer *ctx = (__bridge FjMetalRenderer *)raw;
        id<CAMetalDrawable> drawable = nil;
        id<MTLTexture> target;
        if (readback) {
            target = targetTexture(ctx->device, f);
            if (!target) return false;
        } else {
            CAMetalLayer *layer = overlay ? (__bridge CAMetalLayer *)overlay : ctx->layer;
            if (!layer || !layer.superlayer) return false;
            [CATransaction begin];
            [CATransaction setDisableActions:YES];
            layer.contentsScale = f->scale;
            layer.frame = layer.superlayer.bounds;
            layer.drawableSize = CGSizeMake(f->width, f->height);
            [CATransaction commit];
            drawable = [layer nextDrawable];
            target = drawable.texture;
            // Even when occluded, submit pending atlas updates.
        }

        FjSlice spans[] = {f->quads, f->masks, f->shadows, {NULL, 0}, f->sprites};
        size_t offsets[5], length = aligned(f->clips.len);
        for (int i = 0; i < 5; ++i) {
            offsets[i] = length;
            length += aligned(spans[i].len);
        }
        size_t staging = length;
        length += f->pixels.len;
        if (length > ctx->device.maxBufferLength) return false;

        id<MTLCommandBuffer> commands = [ctx->queue commandBuffer];
        if (!commands) return false;
        unsigned slot = ctx->next++ % Slots;
        dispatch_semaphore_t ready = ctx->ready[slot];
        dispatch_semaphore_wait(ready, DISPATCH_TIME_FOREVER);
        if (ctx->buffers[slot].length < length ||
            (ctx->buffers[slot].length > 8 * 1024 * 1024 && length < ctx->buffers[slot].length / 4)) {
            ctx->used[slot] = 0;
            ctx->buffers[slot] = [ctx->device newBufferWithLength:MAX(length, 65536)
                                                           options:MTLResourceStorageModeShared];
        }
        id<MTLBuffer> buffer = ctx->buffers[slot];
        if (!buffer) {
            dispatch_semaphore_signal(ready);
            return false;
        }
        uint8_t *bytes = buffer.contents;
        update(bytes, ctx->used[slot], 0, f->clips);
        for (int i = 0; i < 5; ++i) {
            update(bytes, ctx->used[slot], offsets[i], spans[i]);
        }
        ctx->used[slot] = staging;
        if (f->upload_count) {
            memcpy(bytes + staging, f->pixels.bytes, f->pixels.len);
            id<MTLBlitCommandEncoder> blit = [commands blitCommandEncoder];
            if (!blit) {
                dispatch_semaphore_signal(ready);
                return false;
            }
            for (size_t i = 0; i < f->upload_count; ++i) {
                FjUpload u = f->uploads[i];
                [blit copyFromBuffer:buffer sourceOffset:staging + u.offset sourceBytesPerRow:u.row_pitch
                     sourceBytesPerImage:(NSUInteger)u.row_pitch * u.height
                     sourceSize:MTLSizeMake(u.width, u.height, 1)
                     toTexture:(__bridge id<MTLTexture>)f->textures[u.texture]
                     destinationSlice:0 destinationLevel:0 destinationOrigin:MTLOriginMake(u.x,u.y,0)];
            }
            [blit endEncoding];
        }
        if (target) {
            MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
            MTLRenderPassColorAttachmentDescriptor *attachment = pass.colorAttachments[0];
            attachment.texture = target;
            attachment.loadAction = MTLLoadActionClear;
            attachment.storeAction = MTLStoreActionStore;
            const float *c = f->clear;
            attachment.clearColor = MTLClearColorMake(c[0]*c[3], c[1]*c[3], c[2]*c[3], c[3]);
            id<MTLRenderCommandEncoder> encoder = [commands renderCommandEncoderWithDescriptor:pass];
            if (!encoder) {
                dispatch_semaphore_signal(ready);
                return false;
            }
            draw(encoder, ctx, buffer, f, offsets);
            [encoder endEncoding];
            if (drawable) [commands presentDrawable:drawable];
        }
        // Private render targets work on both discrete and unified-memory
        // Macs. Copy to CPU-readable storage only for explicit readback.
        id<MTLBuffer> output = nil;
        size_t rowBytes = aligned(f->width * 4);
        if (readback) {
            output = [ctx->device newBufferWithLength:rowBytes * f->height options:MTLResourceStorageModeShared];
            id<MTLBlitCommandEncoder> copy = output ? [commands blitCommandEncoder] : nil;
            if (!copy) {
                dispatch_semaphore_signal(ready);
                return false;
            }
            [copy copyFromTexture:target sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0,0,0)
                 sourceSize:MTLSizeMake(f->width, f->height, 1) toBuffer:output destinationOffset:0
                 destinationBytesPerRow:rowBytes destinationBytesPerImage:rowBytes * f->height];
            [copy endEncoding];
        }
        [commands addCompletedHandler:^(id<MTLCommandBuffer> done) {
            (void)done;
            dispatch_semaphore_signal(ready);
        }];
        [commands commit];
        if (readback) {
            [commands waitUntilCompleted];
            if (commands.status != MTLCommandBufferStatusCompleted) return false;
            for (size_t i = 0; i < f->height; ++i)
                memcpy(readback + i * f->width * 4, (uint8_t *)output.contents + i * rowBytes, f->width * 4);
        }
        return true;
    }
}

#ifdef FUJU_COMPOSITION
// A group between two neighbouring drawing segments. Only the client
// content inherits the viewport clip. Foreground commands use window space.
@interface FjLayerGroup : NSObject {
@public
    CALayer *group, *clip, *content;
    CAMetalLayer *foreground;
}
@end
@implementation FjLayerGroup
- (void)dealloc {
    [group removeFromSuperlayer];
}
@end

void *fj_layer_create(void *raw, void **client) {
    @autoreleasepool {
        FjMetalRenderer *ctx = (__bridge FjMetalRenderer *)raw;
        CALayer *parent = ctx->layer.superlayer;
        if (!parent) return NULL;
        FjLayerGroup *g = [FjLayerGroup new];
        [CATransaction begin];
        [CATransaction setDisableActions:YES];
        g->group = [CALayer layer];
        g->group.hidden = YES;
#if TARGET_OS_OSX
        g->group.geometryFlipped = !parent.contentsAreFlipped;
#endif
        g->group.frame = parent.bounds;
        [parent addSublayer:g->group];
        g->clip = [CALayer layer];
        g->clip.masksToBounds = YES;
        [g->group addSublayer:g->clip];
        g->content = [CALayer layer];
        [g->clip addSublayer:g->content];
        [CATransaction commit];
        *client = (__bridge void *)g->content;
        return (__bridge_retained void *)g;
    }
}

void fj_layer_place(void *raw, const float *rects) {
    FjLayerGroup *g = (__bridge FjLayerGroup *)raw;
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    g->group.hidden = !rects;
    if (rects) {
        g->group.frame = g->group.superlayer.bounds;
        g->clip.frame = CGRectMake(rects[4], rects[5], rects[6], rects[7]);
        g->content.contentsScale = rects[8];
        g->content.frame = CGRectMake(rects[0] - rects[4], rects[1] - rects[5], rects[2], rects[3]);
    }
    [CATransaction commit];
}

void *fj_layer_foreground(void *raw, void *owner, bool show) {
    @autoreleasepool {
        FjLayerGroup *g = (__bridge FjLayerGroup *)raw;
        FjMetalRenderer *ctx = (__bridge FjMetalRenderer *)owner;
        [CATransaction begin];
        [CATransaction setDisableActions:YES];
        g->group.frame = g->group.superlayer.bounds;
        if (show && !g->foreground) {
            g->foreground = [CAMetalLayer layer];
            g->foreground.device = ctx->device;
            g->foreground.pixelFormat = MTLPixelFormatBGRA8Unorm;
            g->foreground.opaque = NO;
            g->foreground.framebufferOnly = YES;
            [g->group addSublayer:g->foreground];
        }
        g->foreground.hidden = !show;
        [CATransaction commit];
        return (__bridge void *)g->foreground;
    }
}

void fj_layer_raise(void *raw) {
    FjLayerGroup *g = (__bridge FjLayerGroup *)raw;
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    [g->group.superlayer addSublayer:g->group];
    [CATransaction commit];
}
#endif
