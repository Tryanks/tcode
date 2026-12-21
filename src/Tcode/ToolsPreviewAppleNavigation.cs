using System.Runtime.InteropServices;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed partial class ApplePreview
    {
        [DllImport(ObjC)]
        private static extern nint objc_allocateClassPair(nint parent, [MarshalAs(UnmanagedType.LPUTF8Str)] string name, nuint bytes);
        [DllImport(ObjC)] private static extern void objc_registerClassPair(nint type);
        [DllImport(ObjC)] private static extern void objc_disposeClassPair(nint type);
        [DllImport(ObjC)]
        private static extern byte class_addMethod(nint type, nint selector, nint handler, [MarshalAs(UnmanagedType.LPUTF8Str)] string encoding);

        private static readonly Dictionary<nint, ApplePreview> delegates = [];
        private static nint delegateClass;
        private nint observer;
        private nint activeNavigation;
        public string? Failure { get; private set; }

        private unsafe bool ObserveNavigation()
        {
            if (delegateClass == 0)
            {
                var type = objc_allocateClassPair(objc_getClass("NSObject"), "TcodePreviewNavigationDelegate", 0);
                if (type == 0) return false;
                var start = (nint)(delegate* unmanaged<nint, nint, nint, nint, void>)&Started;
                var fail = (nint)(delegate* unmanaged<nint, nint, nint, nint, nint, void>)&Failed;
                if (class_addMethod(type, sel_registerName("webView:didStartProvisionalNavigation:"), start, "v@:@@") == 0 ||
                    class_addMethod(type, sel_registerName("webView:didFailProvisionalNavigation:withError:"), fail, "v@:@@@") == 0 ||
                    class_addMethod(type, sel_registerName("webView:didFailNavigation:withError:"), fail, "v@:@@@") == 0)
                {
                    objc_disposeClassPair(type);
                    return false;
                }
                objc_registerClassPair(type);
                delegateClass = type;
            }
            observer = Send(delegateClass, "new");
            if (observer == 0) return false;
            delegates.Add(observer, this);
            Send(view, "setNavigationDelegate:", observer);
            return true;
        }

        [UnmanagedCallersOnly]
        private static void Started(nint caller, nint selector, nint webView, nint navigation)
        {
            if (!delegates.TryGetValue(caller, out var page)) return;
            page.activeNavigation = navigation;
            page.Failure = null;
        }

        [UnmanagedCallersOnly]
        private static void Failed(nint caller, nint selector, nint webView, nint navigation, nint error)
        {
            if (!delegates.TryGetValue(caller, out var page) || page.activeNavigation != navigation ||
                error == 0 || Send(error, "code") is -999 or 102) return;
            page.Failure = Marshal.PtrToStringUTF8(Send(Send(error, "localizedDescription"), "UTF8String"));
        }

        private void StopObserving()
        {
            if (observer == 0) return;
            Send(view, "setNavigationDelegate:", 0);
            delegates.Remove(observer);
            Send(observer, "release");
            observer = 0;
        }
    }
}
