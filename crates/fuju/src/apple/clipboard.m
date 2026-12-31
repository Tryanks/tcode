#import <Foundation/Foundation.h>
#import <TargetConditionals.h>
#if TARGET_OS_OSX
#import <AppKit/AppKit.h>
#define Pasteboard NSPasteboard
#define General NSPasteboard.generalPasteboard
#else
#import <UIKit/UIKit.h>
#define Pasteboard UIPasteboard
#define General UIPasteboard.generalPasteboard
#endif

// Each operation borrows bytes synchronously or returns a malloc copy. A
// denied pasteboard read is an unavailable value for the application.
static uint8_t *copyBytes(NSData *data, size_t *len) {
    if (!data || data.length > 256 * 1024 * 1024) return NULL;
    *len = data.length;
    uint8_t *bytes = malloc(MAX(*len, 1));
    if (bytes && *len) memcpy(bytes, data.bytes, *len);
    return bytes;
}

uint8_t *fj_clip_image(size_t *len, uint8_t *format) {
    @autoreleasepool {
        if (![NSThread isMainThread]) return NULL;
        @try {
            NSArray *types = @[@"public.png", @"public.jpeg", @"public.tiff", @"public.heic"];
            for (NSUInteger index = 0; index < types.count; ++index) {
#if TARGET_OS_OSX
                NSData *data = [General dataForType:types[index]];
#else
                NSData *data = [General dataForPasteboardType:types[index]];
#endif
                if (!data.length) continue;
                *format = index;
                return copyBytes(data, len);
            }
#if TARGET_OS_IOS
            UIImage *image = General.image;
            if (image) {
                *format = 0;
                return copyBytes(UIImagePNGRepresentation(image), len);
            }
#endif
        } @catch (__unused NSException *exception) {}
        return NULL;
    }
}

bool fj_clip_png(const uint8_t *bytes, size_t len) {
    @autoreleasepool {
        if (![NSThread isMainThread]) return false;
        @try {
            NSData *data = [NSData dataWithBytes:bytes length:len];
            Pasteboard *board = General;
#if TARGET_OS_OSX
            NSPasteboardItem *item = [NSPasteboardItem new];
            if (![item setData:data forType:NSPasteboardTypePNG]) return false;
            [board clearContents];
            return [board writeObjects:@[item]];
#else
            NSInteger previous = board.changeCount;
            [board setData:data forPasteboardType:@"public.png"];
            return previous != board.changeCount;
#endif
        } @catch (__unused NSException *exception) {
            return false;
        }
    }
}

#if TARGET_OS_IOS
bool fj_ios_copy(const uint8_t *bytes, size_t len, const uint8_t *html, size_t htmlLen) {
    @autoreleasepool {
        if (![NSThread isMainThread]) return false;
        @try {
            NSString *text = [[NSString alloc] initWithBytes:bytes length:len encoding:NSUTF8StringEncoding];
            UIPasteboard *board = UIPasteboard.generalPasteboard;
            NSInteger previous = board.changeCount;
            if (html) {
                board.items = @[@{@"public.utf8-plain-text":text,
                    @"public.html":[NSData dataWithBytes:html length:htmlLen]}];
            } else {
                board.string = text;
            }
            return board.changeCount != previous && [board.string isEqualToString:text];
        } @catch (__unused NSException *exception) {
            return false;
        }
    }
}

uint8_t *fj_ios_paste(size_t *len, bool html) {
    @autoreleasepool {
        if (![NSThread isMainThread]) return NULL;
        @try {
            UIPasteboard *board = UIPasteboard.generalPasteboard;
            NSData *data = html ? [board dataForPasteboardType:@"public.html"]
                : [board.string dataUsingEncoding:NSUTF8StringEncoding];
            return copyBytes(data, len);
        } @catch (__unused NSException *exception) {
            return NULL;
        }
    }
}
#endif
