#if IOS
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using Foundation;
using ObjCRuntime;
using UIKit;

namespace Tcode;

internal static unsafe partial class IosPairLinks
{
    private const string ObjC = "/usr/lib/libobjc.A.dylib";
    private static delegate* unmanaged<nint, nint, nint, nint, nint, void> connect;
    private static delegate* unmanaged<nint, nint, nint, nint, void> open;

    [LibraryImport(ObjC, EntryPoint = "class_getInstanceMethod")]
    private static partial nint Method(nint type, nint selector);
    [LibraryImport(ObjC, EntryPoint = "method_setImplementation")]
    private static partial nint Replace(nint method, nint implementation);

    internal static string Scene(Fuju.AppWindow window) =>
        Runtime.GetNSObject<UIWindow>(window.NativeHandle)?.WindowScene?.Session.PersistentIdentifier ?? "";

    // SAFETY: Both selectors have UIKit's declared object arguments. Chain the original Fuju implementation first.
    [ModuleInitializer]
    internal static void Install()
    {
        var type = Class.GetHandle(typeof(Fuju.iOS.FujuSceneDelegate));
        nint onConnect = Method(type, Selector.GetHandle("scene:willConnectToSession:options:"));
        nint onOpen = Method(type, Selector.GetHandle("scene:openURLContexts:"));
        if (onConnect == 0 || onOpen == 0) return;
        connect = (delegate* unmanaged<nint, nint, nint, nint, nint, void>)Replace(onConnect,
            (nint)(delegate* unmanaged<nint, nint, nint, nint, nint, void>)&Connect);
        open = (delegate* unmanaged<nint, nint, nint, nint, void>)Replace(onOpen,
            (nint)(delegate* unmanaged<nint, nint, nint, nint, void>)&Open);
    }

    [UnmanagedCallersOnly]
    private static void Connect(nint self, nint cmd, nint scene, nint session, nint options)
    {
        connect(self, cmd, scene, session, options);
        Deliver(scene, Runtime.GetNSObject<UISceneConnectionOptions>(options)?.UrlContexts);
    }

    [UnmanagedCallersOnly]
    private static void Open(nint self, nint cmd, nint scene, nint urls)
    {
        open(self, cmd, scene, urls);
        Deliver(scene, Runtime.GetNSObject<NSSet<UIOpenUrlContext>>(urls));
    }

    private static void Deliver(nint scene, NSSet<UIOpenUrlContext>? contexts)
    {
        if (contexts == null || Runtime.GetNSObject<UIScene>(scene)?.Session.PersistentIdentifier is not { } id) return;
        foreach (var context in contexts)
            if (context.Url.AbsoluteString is { } link && PairLinks.IsInvitation(link))
                PairLinks.Receive(link, id);
    }
}
#endif
