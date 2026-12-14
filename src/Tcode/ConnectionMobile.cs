#if IOS || ANDROID
using Tcode.Remote;

namespace Tcode;

internal sealed partial class Connection
{
#if IOS
    internal static string DeviceDataDirectory => System.IO.Path.Combine(
        Foundation.NSFileManager.DefaultManager.GetUrls(Foundation.NSSearchPathDirectory.ApplicationSupportDirectory,
            Foundation.NSSearchPathDomain.User)[0].Path!, "tcode");
    private static RemoteClient Client() => new(DeviceDataDirectory, UIKit.UIDevice.CurrentDevice.Name, "iOS");
#else
    internal static string DeviceDataDirectory => Android.App.Application.Context.FilesDir!.AbsolutePath;
    private static RemoteClient Client() => new(DeviceDataDirectory, Android.OS.Build.Model ?? "Android", "Android");
#endif
}
#endif
