using Fuju;
#if ANDROID
using Android.Runtime;
using Android.Views;
#elif IOS
using ObjCRuntime;
using UIKit;
#endif

namespace Tcode;

internal static class GestureFeedback
{
    internal static void Threshold(Node source, bool crossed = true)
    {
#if ANDROID
        if (ViewFor(source) is not { } view) return;
        var effect = !OperatingSystem.IsAndroidVersionAtLeast(34) ? FeedbackConstants.ContextClick :
            crossed ? FeedbackConstants.GestureThresholdActivate : FeedbackConstants.GestureThresholdDeactivate;
        view.PerformHapticFeedback(effect);
#elif IOS
        if (ViewFor(source) is not { } view) return;
        using var impact = UIImpactFeedbackGenerator.GetFeedbackGenerator(UIImpactFeedbackStyle.Light, view);
        impact.ImpactOccurred();
#endif
    }

    internal static void Selection(Node source)
    {
#if ANDROID
        ViewFor(source)?.PerformHapticFeedback(OperatingSystem.IsAndroidVersionAtLeast(34)
            ? FeedbackConstants.SegmentTick : FeedbackConstants.ClockTick);
#elif IOS
        if (ViewFor(source) is not { } view) return;
        using var generator = UISelectionFeedbackGenerator.GetFeedbackGenerator(view);
        generator.SelectionChanged();
#endif
    }

#if ANDROID
    private static View? ViewFor(Node source) => Java.Lang.Object.GetObject<View>(
        source.WindowHost?.AppWindow.NativeHandle ?? 0, JniHandleOwnership.DoNotTransfer);
#elif IOS
    private static UIView? ViewFor(Node source) => Runtime.GetNSObject<UIView>(source.WindowHost?.AppWindow.NativeHandle ?? 0);
#endif
}
