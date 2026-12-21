#if IOS
using Foundation;
using Fuju;
using ObjCRuntime;
using PhotosUI;
using UIKit;

namespace Tcode;

internal static class PhotoLibrary
{
    internal static async Task<StorageItem[]> Pick(AppWindow window, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        var presenter = Runtime.GetNSObject<UIWindow>(window.NativeHandle)?.RootViewController;
        while (presenter?.PresentedViewController is { } next) presenter = next;
        if (presenter == null) return [];
        using var options = new PHPickerConfiguration
        {
            Filter = PHPickerFilter.ImagesFilter, SelectionLimit = 0,
            PreferredAssetRepresentationMode = PHPickerConfigurationAssetRepresentationMode.Compatible
        };
        using var selection = new Selection();
        using var picker = new PHPickerViewController(options) { Delegate = selection };
        await presenter.PresentViewControllerAsync(picker, true);
        try
        {
            var photos = await selection.Result.Task.WaitAsync(cancel);
            return photos.Select((result, index) => Photo(result.ItemProvider, index + 1)).ToArray();
        }
        finally
        {
            if (picker.PresentingViewController != null) await picker.DismissViewControllerAsync(true);
        }
    }

    private sealed class Selection : PHPickerViewControllerDelegate
    {
        internal readonly TaskCompletionSource<PHPickerResult[]> Result = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public override void DidFinishPicking(PHPickerViewController picker, PHPickerResult[] results) => Result.TrySetResult(results);
    }

    private static readonly (string Type, string Extension)[] Formats =
        [("public.png", ".png"), ("public.jpeg", ".jpg"), ("com.compuserve.gif", ".gif"), ("org.webmproject.webp", ".webp")];

    internal static StorageItem[] Paste(NSItemProvider[] providers)
    {
        var photos = providers.Where(p => p.HasItemConformingTo("public.image"))
            .Select((p, index) => Photo(p, index + 1)).ToArray();
        if (photos.Length != 0) MobileDiagnostics.Record("clipboard-images");
        return photos;
    }

    internal static StorageItem[] Paste()
    {
        var board = UIPasteboard.General;
        if (!board.HasImages) return [];
        var items = board.Items;
        var photos = new List<StorageItem>();
        foreach (var item in items)
            if (Snapshot(item, "photo-" + (photos.Count + 1)) is { } photo) photos.Add(photo);
        if (photos.Count == 0)
            foreach (var image in board.Images ?? [])
                if (image.AsPNG() is { } png) photos.Add(new PastedImage("photo-" + (photos.Count + 1) + ".png", png));
        if (photos.Count == 0) throw new InvalidDataException();
        MobileDiagnostics.Record("clipboard-images");
        return photos.ToArray();
    }

    private static FileItem? Snapshot(NSDictionary item, string name)
    {
        foreach (var (type, extension) in Formats)
            if (item[type] is NSData { Length: > 0 } data) return new PastedImage(name + extension, data);
        if (item.Values.OfType<UIImage>().FirstOrDefault()?.AsPNG() is { } png)
            return new PastedImage(name + ".png", png);
        foreach (var type in new[] { "public.heic", "public.heif", "public.tiff", "public.avif", "com.apple.uikit.image" })
        {
            if (item[type] is not NSData { Length: > 0 } encoded) continue;
            using var image = UIImage.LoadFromData(encoded);
            if (image?.AsPNG() is { } converted) return new PastedImage(name + ".png", converted);
        }
        return null;
    }

    private sealed class PastedImage(string name, NSData content) : FileItem(name, null)
    {
        public override bool CanWrite => false;

        public override Task<Stream> OpenReadAsync(CancellationToken cancellationToken = default)
        {
            cancellationToken.ThrowIfCancellationRequested();
            return Task.FromResult(content.AsStream());
        }

        public override Task<Stream> OpenWriteAsync(CancellationToken cancellationToken = default) =>
            throw new NotSupportedException();
    }

    private static FileItem Photo(NSItemProvider source, int index)
    {
        string name = Path.GetFileNameWithoutExtension(source.SuggestedName) ?? "";
        if (string.IsNullOrWhiteSpace(name)) name = "photo-" + index;
        foreach (var (type, extension) in Formats)
            if (source.HasItemConformingTo(type)) return new PickedImage(name + extension, source, type);
        return new PickedImage(name + ".jpg", source, null);
    }

    private sealed class PickedImage(string name, NSItemProvider provider, string? type) : FileItem(name, null)
    {
        public override bool CanWrite => false;

        public override async Task<Stream> OpenReadAsync(CancellationToken cancellationToken = default)
        {
            cancellationToken.ThrowIfCancellationRequested();
            if (type != null)
            {
                var read = provider.LoadDataRepresentationAsync(type, out var progress);
                using var registration = cancellationToken.Register(progress.Cancel);
                return (await read.ConfigureAwait(false)).AsStream();
            }
            var decode = provider.LoadObjectAsync<UIImage>(out var load);
            using var stop = cancellationToken.Register(load.Cancel);
            using var image = await decode.ConfigureAwait(false);
            return image?.AsJPEG(.92f)?.AsStream() ?? throw new InvalidDataException(Name);
        }

        public override Task<Stream> OpenWriteAsync(CancellationToken cancellationToken = default) =>
            throw new NotSupportedException();
    }
}
#endif
