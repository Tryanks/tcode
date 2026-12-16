#if ANDROID
using Android.Content;
using Android.Webkit;
using Fuju;

namespace Tcode;

internal static class AndroidClipboard
{
    internal static Android.Net.Uri[] Items(ClipData clip) => Enumerable.Range(0, clip.ItemCount)
        .Select(index => clip.GetItemAt(index)?.Uri).OfType<Android.Net.Uri>().ToArray();

    internal static async Task<StorageItem[]> Read(CancellationToken cancel)
    {
        if (Android.App.Application.Context.GetSystemService(Context.ClipboardService) is not ClipboardManager manager ||
            manager.PrimaryClip is not { } clip) return [];
        var items = Items(clip);
        return await Task.Run(() => Files(items), cancel);
    }

    internal static StorageItem[] Files(Android.Net.Uri[] items)
    {
        if (Android.App.Application.Context.ContentResolver is not { } resolver) return [];
        var files = new List<StorageItem>();
        foreach (var uri in items)
        {
            if (uri.Scheme != "content") continue;
            var type = resolver.GetType(uri) ?? "";
            var extension = MimeTypeMap.Singleton?.GetExtensionFromMimeType(type);
            string? name = null;
            using (var row = resolver.Query(uri, ["_display_name"], null, null, null))
                if (row?.MoveToFirst() == true && row.GetColumnIndex("_display_name") is >= 0 and var column)
                    name = Path.GetFileName(row.GetString(column));
            if (string.IsNullOrWhiteSpace(name)) name = "attachment";
            if (!Path.HasExtension(name) && !string.IsNullOrWhiteSpace(extension)) name += "." + extension;
            files.Add(new ContentFile(name, resolver, uri));
        }
        return files.ToArray();
    }

    private sealed class ContentFile(string name, ContentResolver resolver, Android.Net.Uri uri) : FileItem(name, null)
    {
        public override bool CanWrite => false;
        public override Task<Stream> OpenReadAsync(CancellationToken cancellationToken = default) =>
            Task.Run(() => resolver.OpenInputStream(uri) ?? throw new FileNotFoundException(Name), cancellationToken);
        public override Task<Stream> OpenWriteAsync(CancellationToken cancellationToken = default) =>
            throw new NotSupportedException();
    }
}
#endif
