#if ANDROID
using Android.App;
using Android.Content;
using Android.Provider;
using Android.Runtime;
using Android.Views;
using Fuju;

namespace Tcode;

internal static class PhotoLibrary
{
    internal static async Task<StorageItem[]> Pick(AppWindow window, CancellationToken cancel)
    {
        if (OperatingSystem.IsAndroidVersionAtLeast(33) &&
            Java.Lang.Object.GetObject<View>(window.NativeHandle, JniHandleOwnership.DoNotTransfer)?.Context is MainActivity activity)
        {
            try { return await activity.PickPhotos(cancel); }
            catch (ActivityNotFoundException) { }
        }
        return await FilePicker.PickFiles(new FilePickerOptions { Types = [FileType.Images] }, cancel);
    }
}

public sealed partial class MainActivity
{
    private const int PhotosRequest = 0x71E5;
    private TaskCompletionSource<Android.Net.Uri[]>? photos;

    [System.Runtime.Versioning.SupportedOSPlatform("android33.0")]
    internal async Task<StorageItem[]> PickPhotos(CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        if (photos != null) return [];
        var answer = new TaskCompletionSource<Android.Net.Uri[]>(TaskCreationOptions.RunContinuationsAsynchronously);
        photos = answer;
        try
        {
            using var intent = new Intent(MediaStore.ActionPickImages);
            intent.SetType("image/*");
            intent.PutExtra(MediaStore.ExtraPickImagesMax, MediaStore.PickImagesMaxLimit);
            StartActivityForResult(intent, PhotosRequest);
            using var registration = cancel.Register(() => RunOnUiThread(() =>
            {
                if (photos == answer && answer.TrySetCanceled(cancel)) FinishActivity(PhotosRequest);
            }));
            var selected = await answer.Task;
            return await Task.Run(() => AndroidClipboard.Files(selected), cancel);
        }
        finally { photos = null; }
    }

    protected override void OnActivityResult(int requestCode, Result resultCode, Intent? data)
    {
        if (requestCode != PhotosRequest || photos == null)
        {
            base.OnActivityResult(requestCode, resultCode, data);
            return;
        }
        photos.TrySetResult(resultCode != Result.Ok ? [] : data?.ClipData is { } clip
            ? AndroidClipboard.Items(clip) : data?.Data is { } uri ? [uri] : []);
    }
}
#endif
