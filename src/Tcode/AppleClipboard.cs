#if !TCODE_BROWSER && !ANDROID
using System.Runtime.InteropServices;
using Fuju;

namespace Tcode;

internal static partial class AppleClipboard
{
    private const string ObjC = "/usr/lib/libobjc.A.dylib";
    [LibraryImport(ObjC, EntryPoint = "objc_getClass", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint Class(string name);
    [LibraryImport(ObjC, EntryPoint = "sel_registerName", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint Sel(string name);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial nint Send(nint target, nint selector);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial nint Send(nint target, nint selector, nint argument);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint String(nint target, nint selector, string text);
    private static nint Key(string key) => String(Class("NSString"), Sel("stringWithUTF8String:"), key);

    internal static StorageItem[] Read()
    {
        bool phone = OperatingSystem.IsIOS();
        var board = Send(Class(phone ? "UIPasteboard" : "NSPasteboard"), Sel("generalPasteboard"));
        if (board == 0) return [];
        if (!phone)
        {
            var names = Send(board, Sel("propertyListForType:"), Key("NSFilenamesPboardType"));
            if (names != 0 && Send(names, Sel("isKindOfClass:"), Class("NSArray")) != 0)
            {
                var files = new List<StorageItem>();
                nint count = Send(names, Sel("count"));
                for (nint i = 0; i < count; i++)
                {
                    var name = Send(names, Sel("objectAtIndex:"), i);
                    if (Send(name, Sel("isKindOfClass:"), Class("NSString")) != 0 &&
                        Marshal.PtrToStringUTF8(Send(name, Sel("UTF8String"))) is { Length: > 0 } path &&
                        Path.IsPathFullyQualified(path)) files.Add(StorageItem.FromPath(path));
                }
                if (files.Count > 0) return files.ToArray();
            }
        }
        nint read = Sel(phone ? "dataForPasteboardType:" : "dataForType:");
        foreach (var (type, extension) in new[] { ("public.png", ".png"), ("public.jpeg", ".jpg"), ("com.compuserve.gif", ".gif"),
            ("org.webmproject.webp", ".webp"), ("public.tiff", ".tiff") })
        {
            var data = Send(board, read, Key(type));
            if (data == 0) continue;
            var count = Send(data, Sel("length"));
            if (count is <= 0 or > AttachmentUpload.MaximumBytes) continue;
            var source = Send(data, Sel("bytes"));
            if (source == 0) continue;
            var bytes = new byte[(int)count];
            Marshal.Copy(source, bytes, 0, bytes.Length);
            return [new MemoryAttachment("pasted-image" + extension, bytes)];
        }
        return [];
    }
}
#endif
