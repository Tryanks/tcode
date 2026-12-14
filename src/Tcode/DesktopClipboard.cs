#if !TCODE_BROWSER && !IOS && !ANDROID
using System.Buffers.Binary;
using System.Runtime.InteropServices;
using Fuju;

namespace Tcode;

internal static unsafe partial class WindowsClipboard
{
    [LibraryImport("user32.dll")]
    private static partial int OpenClipboard(nint owner);
    [LibraryImport("user32.dll")]
    private static partial int CloseClipboard();
    [LibraryImport("user32.dll")]
    private static partial int IsClipboardFormatAvailable(uint format);
    [LibraryImport("user32.dll", EntryPoint = "RegisterClipboardFormatW", StringMarshalling = StringMarshalling.Utf16)]
    private static partial uint Register(string name);
    [LibraryImport("user32.dll")]
    private static partial nint GetClipboardData(uint format);
    [LibraryImport("shell32.dll", EntryPoint = "DragQueryFileW")]
    private static partial uint Query(nint files, uint index, char* name, uint count);
    [LibraryImport("kernel32.dll")]
    private static partial nuint GlobalSize(nint memory);
    [LibraryImport("kernel32.dll")]
    private static partial nint GlobalLock(nint memory);
    [LibraryImport("kernel32.dll")]
    private static partial int GlobalUnlock(nint memory);

    private const uint FileDrop = 15, Bitmap = 8, BitmapV5 = 17;
    private static class Formats
    {
        internal static readonly uint Png = Register("PNG"), MimePng = Register("image/png");
    }

    internal static StorageItem[] Read()
    {
        uint[] images = [Formats.Png, Formats.MimePng, BitmapV5, Bitmap];
        if (IsClipboardFormatAvailable(FileDrop) == 0 && images.All(id => IsClipboardFormatAvailable(id) == 0)) return [];
        if (OpenClipboard(0) == 0) return [];
        try
        {
            var files = GetClipboardData(FileDrop);
            if (files != 0)
            {
                var items = new List<StorageItem>();
                uint count = Query(files, uint.MaxValue, null, 0);
                for (uint i = 0; i < count; i++)
                {
                    uint length = Query(files, i, null, 0);
                    if (length is 0 or > 32767) continue;
                    var buffer = new char[length + 1];
                    fixed (char* pointer = buffer)
                        if (Query(files, i, pointer, length + 1) == length)
                            items.Add(StorageItem.FromPath(new string(buffer, 0, (int)length)));
                }
                if (items.Count > 0) return items.ToArray();
            }
            foreach (var format in images)
            {
                nint handle = GetClipboardData(format);
                if (handle == 0) continue;
                nuint size = GlobalSize(handle);
                if (size is 0 or > AttachmentUpload.MaximumBytes) continue;
                nint pointer = GlobalLock(handle);
                if (pointer == 0) continue;
                try
                {
                    var bytes = new ReadOnlySpan<byte>((void*)pointer, (int)size);
                    if (format == Formats.Png || format == Formats.MimePng) return [new MemoryAttachment("pasted-image.png", bytes.ToArray())];
                    if (BitmapFile(bytes) is { } bmp) return [new MemoryAttachment("pasted-image.bmp", bmp)];
                }
                finally { GlobalUnlock(handle); }
            }
            return [];
        }
        finally { CloseClipboard(); }
    }

    internal static byte[]? BitmapFile(ReadOnlySpan<byte> dib)
    {
        if (dib.Length < 12) return null;
        int header = BinaryPrimitives.ReadInt32LittleEndian(dib);
        if (header is not (12 or 40 or 52 or 56 or 108 or 124) || dib.Length < header) return null;
        int bits = BinaryPrimitives.ReadUInt16LittleEndian(dib[(header == 12 ? 10 : 14)..]);
        if (bits is not (1 or 4 or 8 or 16 or 24 or 32)) return null;
        long entries = header == 12 ? 0 : BinaryPrimitives.ReadUInt32LittleEndian(dib[32..]);
        if (entries == 0 && bits <= 8) entries = 1 << bits;
        int masks = header != 40 ? 0 : BinaryPrimitives.ReadInt32LittleEndian(dib[16..]) switch { 3 => 12, 6 => 16, _ => 0 };
        long offset = header + entries * (header == 12 ? 3 : 4) + masks;
        if (offset >= dib.Length) return null;
        var file = new byte[dib.Length + 14];
        "BM"u8.CopyTo(file);
        BinaryPrimitives.WriteInt32LittleEndian(file.AsSpan(2), file.Length);
        BinaryPrimitives.WriteInt32LittleEndian(file.AsSpan(10), (int)offset + 14);
        dib.CopyTo(file.AsSpan(14));
        return file;
    }
}

internal static partial class LinuxClipboard
{
    private const string Gtk = "libgtk-3.so.0";

    [LibraryImport(Gtk, EntryPoint = "gtk_disable_setlocale")]
    private static partial void DisableSetLocale();
    [LibraryImport(Gtk, EntryPoint = "gtk_init_check")]
    private static partial int Init(nint argc, nint argv);
    [LibraryImport("libgdk-3.so.0", EntryPoint = "gdk_atom_intern", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint Atom(string name, int onlyExisting = 0);
    [LibraryImport(Gtk, EntryPoint = "gtk_clipboard_get")]
    private static partial nint Clipboard(nint selection);
    [LibraryImport(Gtk, EntryPoint = "gtk_clipboard_wait_for_contents")]
    private static partial nint Wait(nint clipboard, nint target);
    [LibraryImport(Gtk, EntryPoint = "gtk_selection_data_get_data_with_length")]
    private static partial nint Data(nint selection, out int length);
    [LibraryImport(Gtk, EntryPoint = "gtk_selection_data_free")]
    private static partial void Free(nint selection);

    private static bool initialized;

    internal static MemoryAttachment? Read(string mime)
    {
        if (!initialized)
        {
            DisableSetLocale();
            if (Init(0, 0) == 0) return null;
            initialized = true;
        }
        var clipboard = Clipboard(Atom("CLIPBOARD"));
        if (clipboard == 0) return null;
        var selection = Wait(clipboard, Atom(mime));
        if (selection == 0) return null;
        try
        {
            nint data = Data(selection, out int length);
            if (data == 0 || length is <= 0 or > AttachmentUpload.MaximumBytes) return null;
            var bytes = new byte[length];
            Marshal.Copy(data, bytes, 0, length);
            return new("pasted-image." + mime["image/".Length..], bytes);
        }
        finally { Free(selection); }
    }
}
#endif
