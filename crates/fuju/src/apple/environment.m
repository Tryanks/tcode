#import <Foundation/Foundation.h>
#import <TargetConditionals.h>
#if TARGET_OS_OSX
#import <AppKit/AppKit.h>
#else
#import <UIKit/UIKit.h>
#endif

typedef struct {
    float safe[4], keyboard;
    bool contrast, reduced;
    uint8_t language[128];
} FjEnvironment;

void fj_environment(void *raw, FjEnvironment *out) {
    @autoreleasepool {
        [NSLocale.preferredLanguages.firstObject getCString:(char *)out->language
            maxLength:sizeof(out->language) encoding:NSUTF8StringEncoding];
#if TARGET_OS_OSX
        NSView *view = (__bridge NSView *)raw;
        NSWorkspace *workspace = NSWorkspace.sharedWorkspace;
        out->contrast = workspace.accessibilityDisplayShouldIncreaseContrast;
        out->reduced = workspace.accessibilityDisplayShouldReduceMotion;
        if (@available(macOS 11, *)) {
            NSEdgeInsets insets = view.safeAreaInsets;
            out->safe[0] = insets.left;
            out->safe[1] = insets.top;
            out->safe[2] = insets.right;
            out->safe[3] = insets.bottom;
        }
#else
        UIView *view = (__bridge UIView *)raw;
        out->contrast = UIAccessibilityDarkerSystemColorsEnabled();
        out->reduced = UIAccessibilityIsReduceMotionEnabled();
        UIEdgeInsets insets = view.safeAreaInsets;
        out->safe[0] = insets.left;
        out->safe[1] = insets.top;
        out->safe[2] = insets.right;
        out->safe[3] = insets.bottom;
        if (@available(iOS 15, *)) {
            CGRect keyboard = view.keyboardLayoutGuide.layoutFrame;
            if (!CGRectIsEmpty(keyboard) && CGRectIntersectsRect(keyboard, view.bounds)) {
                CGFloat height = CGRectGetMaxY(view.bounds) - CGRectGetMinY(keyboard);
                if (height > insets.bottom) out->keyboard = height;
            }
        }
#endif
    }
}

typedef void (*FjObserverCallback)(void *);
@interface FjEnvironmentObserver : NSObject {
@public
    void *context;
    FjObserverCallback changed, dispose;
#if TARGET_OS_IOS
    __weak UIView *frameView;
    CADisplayLink *frames;
#endif
}
@end

@implementation FjEnvironmentObserver
- (void)notify:(NSNotification *)notification {
    changed(context);
}

#if TARGET_OS_IOS
- (void)display:(CADisplayLink *)link {
    [frameView setNeedsDisplay];
}
#endif

- (void)dealloc {
    [NSNotificationCenter.defaultCenter removeObserver:self];
#if TARGET_OS_OSX
    [NSWorkspace.sharedWorkspace.notificationCenter removeObserver:self];
#endif
    dispose(context);
}
@end

void *fj_watch_environment(void *owner, FjObserverCallback changed, FjObserverCallback dispose) {
    FjEnvironmentObserver *observer = [FjEnvironmentObserver new];
    observer->context = owner;
    observer->changed = changed;
    observer->dispose = dispose;
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    [center addObserver:observer selector:@selector(notify:)
        name:NSCurrentLocaleDidChangeNotification object:nil];
#if TARGET_OS_OSX
    [NSWorkspace.sharedWorkspace.notificationCenter addObserver:observer selector:@selector(notify:)
        name:NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification object:nil];
#else
    for (NSNotificationName notification in @[
        UIAccessibilityDarkerSystemColorsStatusDidChangeNotification,
        UIAccessibilityReduceMotionStatusDidChangeNotification,
        UIKeyboardDidChangeFrameNotification, UIKeyboardDidHideNotification,
        UIApplicationDidBecomeActiveNotification
    ]) {
        [center addObserver:observer selector:@selector(notify:) name:notification object:nil];
    }
#endif
    return (__bridge_retained void *)observer;
}

void fj_unwatch_environment(void *observer) {
#if TARGET_OS_IOS
    [((__bridge FjEnvironmentObserver *)observer)->frames invalidate];
#endif
    (void)CFBridgingRelease(observer);
}

#if TARGET_OS_IOS
bool fj_schedule_display(void *owner, bool requested) {
    CADisplayLink *link = ((__bridge FjEnvironmentObserver *)owner)->frames;
    if (!link) return false;
    if (link.paused == requested) link.paused = !requested;
    return requested;
}

bool fj_attach_scene(void *owner, void *raw, bool visible) {
    UIView *view = (__bridge UIView *)raw;
    UIWindow *window = view.window;
    if (!window) return false;
    if (@available(iOS 13, *)) {
        UIWindowScene *scene = window.windowScene;
        if (!scene) {
            for (UIScene *candidate in UIApplication.sharedApplication.connectedScenes) {
                if (![candidate isKindOfClass:UIWindowScene.class]) continue;
                if (![candidate.session.role isEqualToString:UIWindowSceneSessionRoleApplication]) continue;
                if (candidate.activationState == UISceneActivationStateForegroundActive) {
                    scene = (UIWindowScene *)candidate;
                    break;
                }
                if (candidate.activationState == UISceneActivationStateForegroundInactive) {
                    scene = (UIWindowScene *)candidate;
                }
            }
            if (!scene) {
                return [NSBundle.mainBundle objectForInfoDictionaryKey:@"UIApplicationSceneManifest"] == nil;
            }
            window.windowScene = scene;
        }
#if __IPHONE_OS_VERSION_MAX_ALLOWED >= 260000
        if (@available(iOS 26, *)) {
            window.frame = scene.effectiveGeometry.coordinateSpace.bounds;
        } else
#endif
        {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
            window.frame = scene.coordinateSpace.bounds;
#pragma clang diagnostic pop
        }
#if __IPHONE_OS_VERSION_MAX_ALLOWED >= 270000
        if (@available(iOS 27, *)) {
            FjEnvironmentObserver *observer = (__bridge FjEnvironmentObserver *)owner;
            observer->frameView = view;
            CADisplayLink *link = [scene displayLinkWithTarget:observer selector:@selector(display:)];
            float maximum = scene.screen.maximumFramesPerSecond;
            link.preferredFrameRateRange = CAFrameRateRangeMake(1, maximum, maximum);
            link.paused = YES;
            [link addToRunLoop:NSRunLoop.mainRunLoop forMode:NSRunLoopCommonModes];
            observer->frames = link;
        }
#endif
        if (visible) [window makeKeyAndVisible];
        else window.hidden = YES;
        [window layoutIfNeeded];
    }
    return true;
}
#endif
