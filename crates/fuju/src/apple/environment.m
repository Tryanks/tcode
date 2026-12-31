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
            // The guide also covers the bottom safe area with the keyboard down.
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
}
@end

@implementation FjEnvironmentObserver
- (void)notify:(NSNotification *)notification {
    changed(context);
}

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
    (void)CFBridgingRelease(observer);
}

#if TARGET_OS_IOS
// The host uses one application scene. Winit creates its window with
// initWithFrame:, which can leave a perfectly live window off the screen.
bool fj_attach_scene(void *raw, bool visible) {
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
            // UIWindowSceneGeometry lacks coordinateSpace before iOS 26.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
            window.frame = scene.coordinateSpace.bounds;
#pragma clang diagnostic pop
        }
        if (visible) [window makeKeyAndVisible];
        else window.hidden = YES;
        [window layoutIfNeeded];
    }
    return true;
}
#endif
