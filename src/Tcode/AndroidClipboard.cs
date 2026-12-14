#if ANDROID
using Android.Content;
using Android.Webkit;
using Fuju;

namespace Tcode;

internal static class AndroidClipboard
{
    internal static StorageItem[] Read()
    {
        var app = Android.App.Application.Context;
        if (app.GetSystemService(Context.ClipboardService) is not ClipboardManager manager ||
            app.ContentResolver is not { } resolver || manager.PrimaryClip is not { } clip) return [];
        var files = new List<StorageItem>();
        for (int i = 0; i < clip.ItemCount; i++)
        {
            if (clip.GetItemAt(i)?.Uri is not { Scheme: "content" } uri) continue;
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
