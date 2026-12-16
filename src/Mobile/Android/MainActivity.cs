#if ANDROID
using Android.App;
using Android.Content.PM;
using Android.Runtime;
using Android.Views;
using Android.Window;
using Fuju;
using Fuju.Android;
using Java.Interop;
using System.Runtime.InteropServices;

namespace Tcode;

[Activity(MainLauncher = true, Exported = true,
    ConfigurationChanges = ConfigChanges.Orientation | ConfigChanges.ScreenSize | ConfigChanges.ScreenLayout |
        ConfigChanges.SmallestScreenSize | ConfigChanges.UiMode | ConfigChanges.Density | ConfigChanges.Keyboard |
        ConfigChanges.KeyboardHidden | ConfigChanges.FontScale)]
public sealed partial class MainActivity : FujuActivity
{
    private Func<bool>? back;
    private BackCallback? callback;
    private Action? unbindCapture;

    [DllImport("iroh_ffi", EntryPoint = "Java_computer_iroh_IrohAndroid_installAndroidContext")]
    private static extern void InstallAndroidContext(nint environment, nint type, nint application);

    protected override App CreateApp()
    {
        var context = Android.App.Application.Context;
        var type = context.Class;
        InstallAndroidContext(JniEnvironment.EnvironmentPointer, type.Handle, context.Handle);
        GC.KeepAlive(type);
        GC.KeepAlive(context);
        return new MainApp();
    }

    internal static void BindWindow(AppWindow window, Func<bool> navigate,
        Func<Workspace.TranscriptRegion?> transcript, CancellationToken unmounted)
    {
        var surface = Java.Lang.Object.GetObject<View>(window.NativeHandle, JniHandleOwnership.DoNotTransfer);
        if (surface?.Context is not MainActivity activity) return;
        activity.back = navigate;
        if (OperatingSystem.IsAndroidVersionAtLeast(31) && surface is SurfaceView image)
            activity.unbindCapture = new ScrollCapture(image, transcript).Attach();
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
        unbindCapture?.Invoke();
        unbindCapture = null;
        if (OperatingSystem.IsAndroidVersionAtLeast(33) && callback is { } current)
        {
            callback = null;
            OnBackInvokedDispatcher?.UnregisterOnBackInvokedCallback(current);
            current.Dispose();
        }
    }

    protected override void OnDestroy()
    {
        photos?.TrySetResult([]);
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
