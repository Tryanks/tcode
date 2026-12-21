using System.Text.Json.Nodes;
using Fuju;

namespace Tcode;

internal sealed record MessageFile(string Name, string Path, bool Whole, bool Uploaded, ImageResize? Scale = null);

internal sealed class AttachmentTransfer(StorageItem item)
{
    internal StorageItem Item { get; } = item;
    internal bool WaitingForConnection { get; set; }
    internal int Reconnects { get; set; }
    internal CancellationTokenSource? Active { get; set; }
    internal readonly Signal<string> Error = new("");
    internal readonly Signal<int> Percent = new(0);

    internal async Task<MessageFile?> Prepare(SemaphoreSlim worker, bool local, Locale language,
        Func<FileItem, Task<MessageFile?>> upload, CancellationToken cancel)
    {
        await worker.WaitAsync(cancel).ConfigureAwait(false);
        try
        {
            if (Item is FolderItem)
            {
                if (!local || Item.LocalPath is not { } directory)
                    throw new IOException(language.Get("attach.directory_remote").Replace("%{name}", Item.Name));
                return new(Item.Name, directory, false, false);
            }
            var file = (FileItem)Item;
            ImageResize? scaled = null;
            if (AttachmentImage.Matches(file.Name))
            {
                var bytes = await AttachmentUpload.ReadImage(file, language, cancel).ConfigureAwait(false);
                var image = await Task.Run(() => AttachmentImage.Prepare(file.Name, bytes), cancel).ConfigureAwait(false);
                if (image.Bytes.Length > AttachmentUpload.WholeBytes)
                    throw new IOException(language.Get("attach.too_large").Replace("%{name}", Item.Name));
                file = new MemoryAttachment(image.Name, image.Bytes);
                scaled = image.Scale;
            }
            if (local && file.LocalPath is { } path)
            {
                var length = await Task.Run(() => new FileInfo(path).Length, cancel).ConfigureAwait(false);
                return new(file.Name, path, length <= AttachmentUpload.WholeBytes, false);
            }
            var added = await upload(file).ConfigureAwait(false);
            return added == null ? null : added with { Scale = scaled };
        }
        finally { worker.Release(); }
    }
}

internal static class AttachmentUpload
{
    internal enum Decision { Send, Confirm, Refuse, TooLarge }
    internal const int MaximumBytes = 256 * 1024 * 1024;
    internal const int WholeBytes = 10 * 1024 * 1024;
    private const int ChunkBytes = 512 * 1024;
    private const int ShortWriteBytes = 768;

    internal static Decision Decide(string? path, long size, long limit) =>
        size > MaximumBytes ? Decision.TooLarge :
        size <= limit || path is "local" or "lan" ? Decision.Send :
        path == "direct" ? Decision.Confirm : Decision.Refuse;

    internal static async Task<byte[]> ReadImage(FileItem item, Locale locale, CancellationToken cancel)
    {
        await using var input = await item.OpenReadAsync(cancel).ConfigureAwait(false);
        IOException Limit() => new(locale.Get("attach.too_large").Replace("%{name}", item.Name));
        if (input.CanSeek && input.Length > MaximumBytes) throw Limit();
        using var copy = new MemoryStream(input.CanSeek ? (int)input.Length : 0);
        byte[] chunk = new byte[ChunkBytes];
        while (await input.ReadAsync(chunk, cancel).ConfigureAwait(false) is > 0 and var count)
        {
            if (copy.Length + count > MaximumBytes) throw Limit();
            copy.Write(chunk, 0, count);
        }
        return copy.Length == copy.Capacity ? copy.GetBuffer() : copy.ToArray();
    }

    internal static async Task<MessageFile?> Send(Connection machine, string session, FileItem item,
        Func<long, Task<bool>> allow, Action<int> progress, Locale locale, CancellationToken cancel, Action<string>? abandoned = null,
        bool smallWrites = false)
    {
        await using var first = await item.OpenReadAsync(cancel).ConfigureAwait(false);
        long size = 0;
        if (first.CanSeek) size = first.Length;
        else
        {
            var block = new byte[ChunkBytes];
            int read;
            while ((read = await first.ReadAsync(block, cancel).ConfigureAwait(false)) != 0)
            {
                size += read;
                if (size > MaximumBytes) break;
            }
        }
        if (!await allow(size).ConfigureAwait(false)) return null;
        await using var reopened = first.CanSeek ? null : await item.OpenReadAsync(cancel).ConfigureAwait(false);
        var stream = reopened ?? first;
        MobileDiagnostics.Record("attachment-begin");
        var begun = await machine.RequestAsync("query", "begin_upload", new JsonObject
            { ["session_id"] = session, ["name"] = item.Name, ["size"] = size }, cancel).ConfigureAwait(false);
        if ((string?)begun?["type"] != "upload_begun" || (string?)begun["content"] is not { Length: > 0 } path)
            throw new IOException(locale.Get("attach.upload_failed"));
        try
        {
#if ANDROID
            smallWrites |= machine.Path == "lan" && Android.OS.Build.Hardware is "ranchu" or "goldfish";
#endif
            byte[] buffer = new byte[smallWrites ? ShortWriteBytes : ChunkBytes];
            if (smallWrites) MobileDiagnostics.Record("attachment-small-writes");
            int shown = -1;
            MobileDiagnostics.Record("attachment-reading");
            long offset = 0;
            int read;
            while ((read = await stream.ReadAsync(buffer, cancel).ConfigureAwait(false)) > 0)
            {
                if (offset + read > size) throw new IOException(locale.Get("attach.changed").Replace("%{name}", item.Name));
                if (offset == 0) MobileDiagnostics.Record("attachment-writing");
                var written = await machine.RequestAsync("query", "write_upload", new JsonObject { ["session_id"] = session,
                    ["path"] = path, ["offset"] = offset, ["bytes"] = Convert.ToBase64String(buffer, 0, read) }, cancel).ConfigureAwait(false);
                if ((string?)written?["type"] != "upload_written") throw new IOException(locale.Get("attach.upload_failed"));
                if (offset == 0) MobileDiagnostics.Record("attachment-acknowledged");
                offset += read;
                int percent = (int)(100L * offset / size);
                if (percent != shown)
                {
                    shown = percent;
                    progress(percent);
                }
            }
            if (offset != size) throw new IOException(locale.Get("attach.changed").Replace("%{name}", item.Name));
            return new(item.Name, path, offset <= WholeBytes, true);
        }
        catch (Exception transfer)
        {
            try
            {
                if (!await Discard(machine, session, path).ConfigureAwait(false)) abandoned?.Invoke(path);
            }
            catch (Exception cleanup) { throw new AggregateException(transfer, cleanup); }
            throw;
        }
    }

    internal static async Task<bool> Discard(Connection machine, string session, string path)
    {
        if (machine.Closed) return false;
        try
        {
            await machine.RequestAsync("query", "discard_upload", new JsonObject
                { ["session_id"] = session, ["path"] = path }).ConfigureAwait(false);
            return true;
        }
        catch (Exception error) when (machine.Closed && error is not Connection.Rejected) { return false; }
    }
}
