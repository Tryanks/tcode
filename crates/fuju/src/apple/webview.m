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

// Only the outer view tracks the visible area. Resizing WebKit on every
// scroll would reflow the document and change the page's own scroll offset.
#if TARGET_OS_OSX
@interface FjWebPort : NSView
@end
@implementation FjWebPort
- (BOOL)isFlipped { return YES; }
- (BOOL)wantsDefaultClipping { return YES; }
- (NSView *)hitTest:(NSPoint)point {
    if (self.hidden || !NSPointInRect([self convertPoint:point fromView:self.superview], self.bounds))
        return nil;
    return [super hitTest:point];
}
@end
#else
@interface FjWebPort : UIView
@end
@implementation FjWebPort
@end
#endif

static void hidePage(WKWebView *page, FjWebPort *port) {
#if TARGET_OS_OSX
    NSWindow *window = page.window;
    id focus = window.firstResponder;
    if ([focus isKindOfClass:NSView.class] && [focus isDescendantOf:page])
        [window makeFirstResponder:port.superview];
#else
    [page endEditing:YES];
#endif
    port.hidden = YES;
    page.hidden = YES;
}

bool fj_web_place(const void *raw, const int32_t *edges, double scale) {
    WKWebView *page = (__bridge WKWebView *)raw;
    @try {
        FjWebPort *port = [page.superview isKindOfClass:FjWebPort.class] ?
            (FjWebPort *)page.superview : nil;
        if (!edges) {
            hidePage(page, port);
            return true;
        }
        if (!port) {
            __auto_type parent = page.superview;
            if (!parent) return false;
            port = [[FjWebPort alloc] initWithFrame:page.frame];
#if TARGET_OS_OSX
            port.wantsLayer = YES;
            port.layer.masksToBounds = YES;
            port.autoresizingMask = parent.isFlipped ? NSViewMaxYMargin : NSViewMinYMargin;
            page.autoresizingMask = NSViewNotSizable;
#else
            port.clipsToBounds = YES;
            page.autoresizingMask = UIViewAutoresizingNone;
#endif
            [parent addSubview:port];
            [page removeFromSuperview];
            [port addSubview:page];
        }
        CGFloat left = edges[4] / scale, top = edges[5] / scale;
        CGFloat right = edges[6] / scale, bottom = edges[7] / scale;
        CGRect frame = CGRectMake(left, top, right - left, bottom - top);
#if TARGET_OS_OSX
        if (!port.superview.isFlipped)
            frame.origin.y = NSMaxY(port.superview.bounds) - bottom;
#endif
        port.frame = frame;
        page.frame = CGRectMake(edges[0] / scale - left, edges[1] / scale - top,
            (edges[2] - (double)edges[0]) / scale, (edges[3] - (double)edges[1]) / scale);
        page.hidden = NO;
        port.hidden = NO;
        return true;
    } @catch (__unused NSException *exception) { return false; }
}

void fj_web_detach(const void *raw) {
    WKWebView *page = (__bridge WKWebView *)raw;
    @try {
        if ([page.superview isKindOfClass:FjWebPort.class]) {
            FjWebPort *port = (FjWebPort *)page.superview;
            hidePage(page, port);
            [port removeFromSuperview];
        }
    } @catch (__unused NSException *exception) {}
}
