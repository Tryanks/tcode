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

    internal static StorageItem[] Paste()
    {
        var board = UIPasteboard.General;
        if (!board.HasImages) return [];
        return board.ItemProviders.Where(provider => provider.HasItemConformingTo("public.image"))
            .Select((provider, index) => Photo(provider, index + 1)).ToArray();
    }

    private static FileItem Photo(NSItemProvider source, int index)
    {
        string name = Path.GetFileNameWithoutExtension(source.SuggestedName) ?? "";
        if (string.IsNullOrWhiteSpace(name)) name = "photo-" + index;
        foreach (var (type, extension) in new[] { ("public.png", ".png"), ("public.jpeg", ".jpg"),
            ("com.compuserve.gif", ".gif"), ("org.webmproject.webp", ".webp") })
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
