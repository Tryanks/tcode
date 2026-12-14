using System.Runtime.InteropServices;
using System.Text.Json.Nodes;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed partial class ApplePreview
    {
        private const string SystemLib = "/usr/lib/libSystem.B.dylib";
        [DllImport(ObjC, EntryPoint = "objc_msgSend")]
        private static extern void CallAsync(nint view, nint method, nint body, nint args, nint frame, nint world, nint block);
        [DllImport(ObjC, EntryPoint = "objc_msgSend")]
        private static extern void TakeSnapshot(nint view, nint method, nint config, nint block);
        [DllImport(ObjC, EntryPoint = "objc_msgSend")]
        private static extern nint ImageRepresentation(nint bitmap, nint method, nint type, nint properties);
        [DllImport("/System/Library/Frameworks/UIKit.framework/UIKit")]
        private static extern nint UIImagePNGRepresentation(nint image);
        [DllImport(SystemLib)] private static extern nint _Block_copy(nint block);
        [DllImport(SystemLib)] private static extern void _Block_release(nint block);

        [StructLayout(LayoutKind.Sequential)]
        private struct Block { public nint Class; public int Flags, Reserved; public nint Invoke, Descriptor, Handle; }
        [StructLayout(LayoutKind.Sequential)]
        private struct Descriptor { public nuint Reserved, Size; public nint Copy, Dispose; }

        private static class CompletionBlock
        {
            internal static readonly nint Class = NativeLibrary.GetExport(NativeLibrary.Load(SystemLib), "_NSConcreteStackBlock");
            internal static readonly unsafe nint Descriptor = Create();
            private static unsafe nint Create()
            {
                var descriptor = (Descriptor*)NativeMemory.AllocZeroed((nuint)sizeof(Descriptor));
                descriptor->Size = (nuint)sizeof(Block);
                descriptor->Copy = (nint)(delegate* unmanaged<Block*, Block*, void>)&Copy;
                descriptor->Dispose = (nint)(delegate* unmanaged<Block*, void>)&Release;
                return (nint)descriptor;
            }
            [UnmanagedCallersOnly] private static unsafe void Copy(Block* to, Block* from) =>
                to->Handle = GCHandle.ToIntPtr(GCHandle.Alloc(GCHandle.FromIntPtr(from->Handle).Target));
            [UnmanagedCallersOnly] private static unsafe void Release(Block* block) => GCHandle.FromIntPtr(block->Handle).Free();
            [UnmanagedCallersOnly] internal static unsafe void Invoke(Block* block, nint value, nint error) =>
                ((Action<nint, nint>)GCHandle.FromIntPtr(block->Handle).Target!)(value, error);
        }

        private static unsafe Task<T> WithCompletion<T>(Action<nint> start, Func<nint, T> read)
        {
            var done = new TaskCompletionSource<T>(TaskCreationOptions.RunContinuationsAsynchronously);
            void Finish(nint value, nint error)
            {
                try
                {
                    if (error != 0)
                        throw new InvalidOperationException(Marshal.PtrToStringUTF8(Send(Send(error, "localizedDescription"), "UTF8String")));
                    done.TrySetResult(read(value));
                }
                catch (Exception ex) { done.TrySetException(ex); }
            }
            var state = GCHandle.Alloc((Action<nint, nint>)Finish);
            var block = new Block
            {
                Class = CompletionBlock.Class, Flags = 1 << 25,
                Invoke = (nint)(delegate* unmanaged<Block*, nint, nint, void>)&CompletionBlock.Invoke,
                Descriptor = CompletionBlock.Descriptor, Handle = GCHandle.ToIntPtr(state),
            };
            nint heap;
            try { heap = _Block_copy((nint)(&block)); }
            finally { state.Free(); }
            try { start(heap); }
            finally { _Block_release(heap); }
            return done.Task;
        }

        private static nint NativeString(string s) =>
            MsgUtf8(objc_getClass("NSString"), sel_registerName("stringWithUTF8String:"), s);

        [DllImport(ObjC, EntryPoint = "objc_msgSend")]
        private static extern nint CreateUserScript(nint script, nint selector, nint source, nint atStart, byte mainFrame, nint world);

        private static void AddDocumentAgent(nint configuration, string source)
        {
            var world = Send(objc_getClass("WKContentWorld"), "worldWithName:", NativeString("tcode"));
            var agent = CreateUserScript(Send(objc_getClass("WKUserScript"), "alloc"),
                sel_registerName("initWithSource:injectionTime:forMainFrameOnly:inContentWorld:"), NativeString(source), 0, 1, world);
            Send(Send(configuration, "userContentController"), "addUserScript:", agent);
            Send(agent, "release");
            var observer = CreateUserScript(Send(objc_getClass("WKUserScript"), "alloc"),
                sel_registerName("initWithSource:injectionTime:forMainFrameOnly:inContentWorld:"),
                NativeString(PreviewDocument.ConsoleObserver), 0, 1, Send(objc_getClass("WKContentWorld"), "pageWorld"));
            Send(Send(configuration, "userContentController"), "addUserScript:", observer);
            Send(observer, "release");
        }

        public Task<JsonNode?> Script(string body, bool isolated)
        {
            nint worlds = objc_getClass("WKContentWorld");
            nint world = isolated ? Send(worlds, "worldWithName:", NativeString("tcode")) : Send(worlds, "pageWorld");
            var js = NativeString("return JSON.stringify(await (async () => {" + body + "})()) ?? 'null';");
            return WithCompletion(block => CallAsync(view, sel_registerName("callAsyncJavaScript:arguments:inFrame:inContentWorld:completionHandler:"),
                js, Send(objc_getClass("NSDictionary"), "dictionary"), 0, world, block),
                value => JsonNode.Parse(Marshal.PtrToStringUTF8(Send(value, "UTF8String")) ?? "null"));
        }

        public Task<string> Screenshot(bool fullPage, JsonNode? region)
        {
            if (fullPage && region == null)
                throw new InvalidOperationException("WebKit can capture the viewport or a visible element.");
            nint config = Send(objc_getClass("WKSnapshotConfiguration"), "new");
            try
            {
                if (region != null)
                {
                    var box = VisibleElement(region);
                    MsgRect(config, sel_registerName("setRect:"), new(box.X, box.Y, box.Width, box.Height));
                }
                return WithCompletion(block => TakeSnapshot(view, sel_registerName("takeSnapshotWithConfiguration:completionHandler:"), config, block), EncodeImage);
            }
            finally { Send(config, "release"); }
        }

        private static string EncodeImage(nint image)
        {
            nint data;
            if (OperatingSystem.IsIOS())
                data = UIImagePNGRepresentation(image);
            else
            {
                var tiff = Send(image, "TIFFRepresentation");
                var bitmap = Send(objc_getClass("NSBitmapImageRep"), "imageRepWithData:", tiff);
                data = ImageRepresentation(bitmap, sel_registerName("representationUsingType:properties:"), 4, Send(objc_getClass("NSDictionary"), "dictionary"));
            }
            long count = Send(data, "length");
            if (count is <= 0 or > 11 * 1024 * 1024)
                throw new InvalidOperationException("WebKit screenshot is unavailable or too large");
            var bytes = new byte[(int)count];
            Marshal.Copy(Send(data, "bytes"), bytes, 0, bytes.Length);
            return Convert.ToBase64String(bytes);
        }
    }
}
