#if TCODE_BROWSER
using System.Globalization;
using System.Runtime.InteropServices.JavaScript;
using Fuju;

namespace Tcode;

internal static partial class BrowserAttachments
{
    private static readonly List<Func<Point?, IReadOnlyList<FileItem>, bool>> targets = [];
    private static bool installed;

    [JSImport("globalThis.document.addEventListener")]
    private static partial void Listen(string type, [JSMarshalAs<JSType.Function<JSType.Object>>] Action<JSObject> action, bool capture);
    [JSImport("globalThis.Event.prototype.preventDefault.call")]
    private static partial void PreventDefault(JSObject evt);
    [JSImport("globalThis.Event.prototype.stopImmediatePropagation.call")]
    private static partial void StopPropagation(JSObject evt);
    [JSImport("globalThis.DataTransferItem.prototype.webkitGetAsEntry.call")]
    private static partial JSObject? Entry(JSObject item);
    [JSImport("globalThis.Blob.prototype.slice.call")]
    private static partial JSObject Slice(JSObject blob, int start, int end);
    [JSImport("globalThis.Blob.prototype.arrayBuffer.call")]
    private static partial Task<JSObject> ArrayBuffer(JSObject blob);
    [JSImport("globalThis.Reflect.construct")]
    private static partial byte[] Bytes(JSObject constructor, JSObject[] args);

    [JSImport("globalThis.document.createElement")]
    private static partial JSObject Create(string tag);
    [JSImport("globalThis.document.body.appendChild")]
    private static partial void Append(JSObject element);
    [JSImport("globalThis.Element.prototype.remove.call")]
    private static partial void Remove(JSObject element);
    [JSImport("globalThis.EventTarget.prototype.addEventListener.call")]
    private static partial void On(JSObject input, string type, [JSMarshalAs<JSType.Function<JSType.Object>>] Action<JSObject> action);
    [JSImport("globalThis.HTMLInputElement.prototype.showPicker.call")]
    private static partial void ShowPicker(JSObject input);
    [JSImport("globalThis.HTMLElement.prototype.click.call")]
    private static partial void Click(JSObject input);

    internal static async Task<StorageItem[]> PickFiles(bool images, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        using var input = Create("input");
        input.SetProperty("type", "file");
        input.SetProperty("multiple", true);
        input.SetProperty("hidden", true);
        if (images) input.SetProperty("accept", "image/*");
        var selected = new TaskCompletionSource<StorageItem[]>(TaskCreationOptions.RunContinuationsAsynchronously);
        On(input, "cancel", _ => selected.TrySetResult([]));
        On(input, "change", evt =>
        {
            try
            {
                var list = evt.GetPropertyAsJSObject("target")!.GetPropertyAsJSObject("files")!;
                var files = new List<StorageItem>();
                int count = list.GetPropertyAsInt32("length");
                for (int i = 0; i < count; i++)
                    if (list.GetPropertyAsJSObject(i.ToString(CultureInfo.InvariantCulture)) is { } file)
                        files.Add(new BrowserFile(file));
                selected.TrySetResult([.. files]);
            }
            catch (Exception error) { selected.TrySetException(error); }
        });
        Append(input);
        try
        {
            if (input.HasProperty("showPicker")) ShowPicker(input);
            else Click(input);
            return await selected.Task.WaitAsync(cancel);
        }
        finally { Remove(input); }
    }

    internal static void Register(Func<Point?, IReadOnlyList<FileItem>, bool> receive, CancellationToken cancel)
    {
        if (!installed)
        {
            Listen("paste", Handle, true);
            Listen("dragover", Handle, true);
            Listen("drop", Handle, true);
            installed = true;
        }
        targets.Add(receive);
        cancel.Register(() => targets.Remove(receive));
    }

    private static void Handle(JSObject evt)
    {
        if (!evt.GetPropertyAsBoolean("isTrusted") || evt.GetPropertyAsBoolean("defaultPrevented")) return;
        var kind = evt.GetPropertyAsString("type");
        var data = evt.GetPropertyAsJSObject(kind == "paste" ? "clipboardData" : "dataTransfer");
        if (data == null) return;
        Point? point = kind == "paste" ? null : new Point((float)evt.GetPropertyAsDouble("clientX"), (float)evt.GetPropertyAsDouble("clientY"));
        var files = new List<FileItem>();
        if (kind == "dragover")
        {
            var types = data.GetPropertyAsJSObject("types");
            if (types == null || !Enumerable.Range(0, types.GetPropertyAsInt32("length"))
                .Any(i => types.GetPropertyAsString(i.ToString(CultureInfo.InvariantCulture)) == "Files")) return;
        }
        else
        {
            var items = data.GetPropertyAsJSObject("files");
            if (items == null) return;
            var entries = new List<bool>();
            if (kind == "drop" && data.GetPropertyAsJSObject("items") is { } transfer)
            {
                int total = transfer.GetPropertyAsInt32("length");
                for (int i = 0; i < total; i++)
                {
                    var item = transfer.GetPropertyAsJSObject(i.ToString(CultureInfo.InvariantCulture));
                    if (item?.GetPropertyAsString("kind") != "file") continue;
                    entries.Add(item.HasProperty("webkitGetAsEntry") && Entry(item)?.GetPropertyAsBoolean("isDirectory") == true);
                }
            }
            int count = items.GetPropertyAsInt32("length");
            for (int i = 0; i < count; i++)
                if (items.GetPropertyAsJSObject(i.ToString(CultureInfo.InvariantCulture)) is { } file)
                    files.Add(new BrowserFile(file) { Directory = i < entries.Count && entries[i] });
            if (files.Count == 0) return;
        }
        foreach (var receive in targets.ToArray().Reverse())
        {
            if (!receive(point, files)) continue;
            PreventDefault(evt);
            StopPropagation(evt);
            break;
        }
    }

    internal sealed class BrowserFile(JSObject file) : FileItem(file.GetPropertyAsString("name") ?? "attachment", null)
    {
        internal bool Directory { get; init; }
        public override bool CanWrite => false;
        public override Task<Stream> OpenWriteAsync(CancellationToken cancellationToken = default) =>
            throw new NotSupportedException();
        public override Task<Stream> OpenReadAsync(CancellationToken cancellationToken = default)
        {
            cancellationToken.ThrowIfCancellationRequested();
            return Task.FromResult<Stream>(new BlobStream(file, checked((long)file.GetPropertyAsDouble("size"))));
        }
    }

    private sealed class BlobStream(JSObject file, long length) : Stream
    {
        public override long Length => length;
        public override long Position { get; set; }
        public override bool CanRead => true;
        public override bool CanSeek => true;
        internal bool Directory { get; init; }
        public override bool CanWrite => false;

        public override async ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancellationToken = default)
        {
            cancellationToken.ThrowIfCancellationRequested();
            if (Position < 0) throw new IOException();
            if (Position >= length || buffer.Length == 0) return 0;
            int size = (int)Math.Min(length - Position, buffer.Length);
            int start = checked((int)Position);
            using var piece = Slice(file, start, checked(start + size));
            using var data = await ArrayBuffer(piece).WaitAsync(cancellationToken);
            var constructor = JSHost.GlobalThis.GetPropertyAsJSObject("Uint8Array")!;
            var bytes = Bytes(constructor, [data]);
            bytes.CopyTo(buffer);
            Position += bytes.Length;
            return bytes.Length;
        }

        public override long Seek(long offset, SeekOrigin origin)
        {
            long position = checked(offset + (origin switch
            {
                SeekOrigin.Begin => 0, SeekOrigin.Current => Position, SeekOrigin.End => length,
                _ => throw new ArgumentOutOfRangeException(nameof(origin))
            }));
            if (position < 0) throw new IOException();
            return Position = position;
        }

        public override void Flush() { }
        public override void SetLength(long value) => throw new NotSupportedException();
        public override int Read(byte[] buffer, int offset, int count) => throw new NotSupportedException();
        public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();
    }
}
#endif
