#if !TCODE_BROWSER && !ANDROID
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace Tcode;

internal static partial class ApplePairLinks
{
#if IOS
    [LibraryImport("__Internal", EntryPoint = "tcode_mobile_pair_install")]
    private static unsafe partial void Register(delegate* unmanaged<byte*, nint, void> callback);

    [ModuleInitializer]
    internal static unsafe void InstallIos() => Register(&Open);

    [UnmanagedCallersOnly]
    private static unsafe void Open(byte* value, nint length)
    {
        if (value != null && length is > 0 and <= 1024)
            PairLinks.Receive(System.Text.Encoding.UTF8.GetString(new ReadOnlySpan<byte>(value, (int)length)));
    }
#else
    private const string ObjC = "/usr/lib/libobjc.A.dylib";
    private const uint GetUrl = 0x4755524C;
    private const uint DirectObject = 0x2D2D2D2D;
    private static nint recipient;

    [LibraryImport(ObjC, EntryPoint = "objc_getClass", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint Class(string name);
    [LibraryImport(ObjC, EntryPoint = "sel_registerName", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint Selector(string name);
    [LibraryImport(ObjC, EntryPoint = "objc_allocateClassPair", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint AllocateClass(nint parent, string name, nuint extra);
    [LibraryImport(ObjC, EntryPoint = "objc_registerClassPair")]
    private static partial void RegisterClass(nint type);
    [LibraryImport(ObjC, EntryPoint = "class_addMethod", StringMarshalling = StringMarshalling.Utf8)]
    private static unsafe partial byte AddMethod(nint type, nint selector, delegate* unmanaged<nint, nint, nint, nint, void> method, string encoding);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial nint Send(nint receiver, nint selector);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial nint Parameter(nint receiver, nint selector, uint keyword);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial void SetHandler(nint receiver, nint selector, nint target, nint method, uint kind, uint eventId);

    [ModuleInitializer]
    internal static void RegisterAtLaunch()
    {
        if (OperatingSystem.IsMacOS()) InstallMac();
    }

    internal static unsafe void InstallMac()
    {
        if (recipient == 0)
        {
            if (!NativeLibrary.TryLoad("/System/Library/Frameworks/Foundation.framework/Foundation", out _)) return;
            var cls = AllocateClass(Class("NSObject"), "TcodePairEventReceiver", 0);
            if (cls == 0) return;
            AddMethod(cls, Selector("openTcodeURL:reply:"), &Open, "v@:@@");
            RegisterClass(cls);
            recipient = Send(Send(cls, Selector("alloc")), Selector("init"));
        }
        var manager = Send(Class("NSAppleEventManager"), Selector("sharedAppleEventManager"));
        SetHandler(manager, Selector("setEventHandler:andSelector:forEventClass:andEventID:"), recipient,
            Selector("openTcodeURL:reply:"), GetUrl, GetUrl);
    }

    [UnmanagedCallersOnly]
    private static void Open(nint self, nint selector, nint appleEvent, nint reply)
    {
        var parameter = Parameter(appleEvent, Selector("paramDescriptorForKeyword:"), DirectObject);
        var text = Send(Send(parameter, Selector("stringValue")), Selector("UTF8String"));
        if (text != 0) PairLinks.Receive(Marshal.PtrToStringUTF8(text));
    }
#endif
}
#endif
