#if ANDROID
using Android.App;
using Android.Content.PM;
using Android.Runtime;
using Android.Views;
using Android.Window;
using Fuju;
using Fuju.Android;

namespace Tcode;

// Keep the same window and configuration ownership as Fuju's generated activity.
// Its popup handler registers later, so an open popup receives Back first.
[Activity(MainLauncher = true, Exported = true,
    ConfigurationChanges = ConfigChanges.Orientation | ConfigChanges.ScreenSize | ConfigChanges.ScreenLayout |
        ConfigChanges.SmallestScreenSize | ConfigChanges.UiMode | ConfigChanges.Density | ConfigChanges.Keyboard |
        ConfigChanges.KeyboardHidden | ConfigChanges.FontScale)]
public sealed class MainActivity : FujuActivity
{
    private Func<bool>? back;
    private BackCallback? callback;

    protected override App CreateApp() => new MainApp();

    internal static void BindBack(AppWindow window, Func<bool> navigate, CancellationToken unmounted)
    {
        var surface = Java.Lang.Object.GetObject<View>(window.NativeHandle, JniHandleOwnership.DoNotTransfer);
        if (surface?.Context is not MainActivity activity) return;
        activity.back = navigate;
        if (OperatingSystem.IsAndroidVersionAtLeast(33) && activity.OnBackInvokedDispatcher is { } dispatcher)
        {
            activity.callback = new BackCallback(activity);
            dispatcher.RegisterOnBackInvokedCallback(IOnBackInvokedDispatcher.PriorityDefault, activity.callback);
        }
        unmounted.Register(activity.Unbind);
    }

    private void Unbind()
    {
        back = null;
        if (OperatingSystem.IsAndroidVersionAtLeast(33) && callback is { } current)
        {
            callback = null;
            OnBackInvokedDispatcher?.UnregisterOnBackInvokedCallback(current);
            current.Dispose();
        }
    }

    protected override void OnDestroy()
    {
        Unbind();
        base.OnDestroy();
    }

    private bool NavigateBack()
    {
        if (back?.Invoke() != true) return false;
        MobileDiagnostics.Record("back");
        return true;
    }

    public override void OnBackPressed()
    {
        if (NavigateBack()) return;
        if (!OperatingSystem.IsAndroidVersionAtLeast(33)) base.OnBackPressed();
        else Leave();
    }

    private void Leave()
    {
        if (!IsTaskRoot || !MoveTaskToBack(false)) FinishAfterTransition();
    }

    [System.Runtime.Versioning.SupportedOSPlatform("android33.0")]
    private sealed class BackCallback(MainActivity owner) : Java.Lang.Object, IOnBackInvokedCallback
    {
        public void OnBackInvoked()
        {
            if (owner.NavigateBack()) return;
            owner.Leave();
        }
    }
}
#endif
