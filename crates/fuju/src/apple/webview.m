#import <WebKit/WebKit.h>
#import <TargetConditionals.h>

typedef void (*FjCapture)(void *, const unsigned char *, size_t);

// The block can be discarded when a tab closes. Release the Rust receiver
// even if WebKit never invokes the block.
@interface FjWebCapture: NSObject {
@public
    void *context;
    FjCapture complete;
}
@end

@implementation FjWebCapture
- (void)answer:(NSData *)png {
    if (context) {
        void *value = context;
        context = NULL;
        complete(value, png.bytes, png.length);
    }
}
- (void)dealloc { [self answer:nil]; }
@end

void fj_web_snapshot(void *raw, void *context, FjCapture complete) {
    WKWebView *view = (__bridge WKWebView *)raw;
    FjWebCapture *capture = [FjWebCapture new];
    capture->context = context;
    capture->complete = complete;
    @try {
        [view takeSnapshotWithConfiguration:nil completionHandler:^(id image, NSError *error) {
            if (!image || error) { [capture answer:nil]; return; }
            @autoreleasepool {
                @try {
#if TARGET_OS_OSX
                    NSImage *picture = image;
                    CGImageRef cg = [picture CGImageForProposedRect:NULL context:nil hints:nil];
                    if (!cg) { [capture answer:nil]; return; }
                    NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithCGImage:cg];
                    [capture answer:[rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}]];
#else
                    [capture answer:UIImagePNGRepresentation(image)];
#endif
                } @catch (__unused NSException *exception) { [capture answer:nil]; }
            }
        }];
    } @catch (__unused NSException *exception) {
        [capture answer:nil];
    }
}
