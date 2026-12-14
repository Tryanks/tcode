using Fuju;
using Meziantou.Framework.Imaging;
using Meziantou.Framework.Imaging.Formats;

namespace Tcode.Tests;

[TestClass]
public sealed class AttachmentImageTests
{
    private static byte[] ImageBytes(int width, int height, ImageEncoder encoder)
    {
        using var image = new Image<Rgba32>(width, height, new Rgba32(22, 61, 207));
        using var output = new MemoryStream();
        image.Save(output, encoder);
        return output.ToArray();
    }

    [TestMethod]
    public void OriginalPngAndGifAreNotReencoded()
    {
        var png = ImageBytes(64, 64, new PngEncoder());
        var gif = ImageBytes(2100, 8, new GifEncoder());
        Assert.AreSame(png, AttachmentImage.Prepare("sample.png", png).Bytes);
        Assert.AreSame(gif, AttachmentImage.Prepare("sample.gif", gif).Bytes);
    }

    [TestMethod]
    public void OversizedImagesKeepAspectRatioAndExposeTheirNewSize()
    {
        var source = ImageBytes(4096, 128, new JpegEncoder());
        var result = AttachmentImage.Prepare("large.jpg", source);
        Assert.AreEqual(new ImageResize(4096, 128, 2048, 64), result.Scale);
        var info = Image.Identify(result.Bytes);
        Assert.AreEqual(ImageFormat.Jpeg, info.Format);
        Assert.AreEqual(2048, info.Width);
        Assert.AreEqual(64, info.Height);
    }

    [TestMethod]
    public void BitmapIsConvertedToAPortablePng()
    {
        var source = ImageBytes(60, 90, new BmpEncoder());
        var result = AttachmentImage.Prepare("bitmap.bmp", source);
        Assert.AreEqual("bitmap.png", result.Name);
        Assert.AreEqual(ImageFormat.Png, Image.DetectFormat(result.Bytes));
    }

    [TestMethod]
    public void PickerPendingFailedAndRetriedFilesPreventPartialSends()
    {
        var draft = new MessageDraft("previous");
        draft.SelectingFiles.Value = true;
        Assert.IsTrue(draft.FilesUnsettled);
        var transfer = new AttachmentTransfer(new MemoryAttachment("image.png", []));
        draft.Transfers.Add(transfer);
        draft.SelectingFiles.Value = false;
        Assert.IsTrue(draft.FilesUnsettled);
        transfer.Error.Value = "decoding";
        Assert.IsTrue(draft.FilesUnsettled);
        transfer.Error.Value = "";
        Assert.IsTrue(draft.FilesUnsettled);
        draft.Transfers.Remove(transfer);
        Assert.IsFalse(draft.FilesUnsettled);
    }

    [TestMethod]
    public async Task FileSizeControlsLocalPathsAndAFailedRemoteFolderDoesNotBlockTheNextFile()
    {
        var directory = Directory.CreateTempSubdirectory();
        try
        {
            var folder = new AttachmentTransfer(FolderItem.FromPath(directory.FullName));
            using var worker = new SemaphoreSlim(1, 1);
            var locale = new Locale("en");
            static Task<MessageFile?> RejectUpload(FileItem _) => throw new InvalidOperationException();
            Assert.IsFalse((await folder.Prepare(worker, true, locale, RejectUpload, default))!.Whole);
            await Assert.ThrowsExactlyAsync<IOException>(async () => await folder.Prepare(worker, false, locale, RejectUpload, default));
            Assert.AreEqual(1, worker.CurrentCount);
            var path = Path.Combine(directory.FullName, "local.txt");
            var file = new AttachmentTransfer(FileItem.FromPath(path));
            foreach (int extra in new[] { 0, 1 })
            {
                using (var output = File.Create(path)) output.SetLength(AttachmentUpload.WholeBytes + extra);
                var result = await file.Prepare(worker, true, locale, RejectUpload, default);
                Assert.AreEqual(new MessageFile("local.txt", path, extra == 0, false), result);
            }
        }
        finally { directory.Delete(true); }
    }
}
