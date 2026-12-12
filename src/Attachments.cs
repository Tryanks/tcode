using Fuju;
using static Fuju.UI;

namespace Tcode;

internal static class Attachments
{
    internal const int Limit = 5 * 1024 * 1024;

    public static async Task<AgentImage> Load(FileItem file, CancellationToken token)
    {
        await using var input = await file.OpenReadAsync(token);
        using var contents = new MemoryStream();
        var buffer = new byte[65536];
        int bytes;
        while ((bytes = await input.ReadAsync(buffer, token)) > 0)
        {
            if (contents.Length + bytes > Limit) throw new InvalidDataException("Each image must be 5 MiB or smaller.");
            contents.Write(buffer, 0, bytes);
        }
        var data = contents.ToArray();
        string mediaType = data switch
        {
            [137, 80, 78, 71, 13, 10, 26, 10, ..] => "image/png",
            [255, 216, 255, ..] => "image/jpeg",
            [71, 73, 70, 56, 55 or 57, 97, ..] => "image/gif",
            [82, 73, 70, 70, _, _, _, _, 87, 69, 66, 80, ..] => "image/webp",
            _ => throw new InvalidDataException("Select a PNG, JPEG, GIF or WebP image.")
        };
        return new(file.Name, mediaType, data);
    }
}

internal sealed partial class Shell
{
    private readonly Signal<AgentImage[]> attachments = new([]);

    private async Task Attach(CancellationToken token)
    {
        var target = (project.Peek(), selected.Peek());
        try
        {
            var files = await FilePicker.PickFiles(new()
            {
                Title = "Attach images",
                Types = [new FileType("Images", "png", "jpg", "jpeg", "gif", "webp")]
            }, token);
            if (files.Length + attachments.Peek().Length > 4)
                throw new ArgumentException("Attach up to four images per message.");
            var images = new List<AgentImage>();
            foreach (var file in files) images.Add(await Attachments.Load(file, token));
            if (target == (project.Peek(), selected.Peek()))
                attachments.Value = [.. attachments.Peek(), .. images];
        }
        catch (OperationCanceledException) { }
        catch (Exception ex) { error.Value = ex.Message; }
    }

    private Node Attached()
    {
        var strip = Row().Gap(10);
        foreach (var item in attachments.Value)
        {
            strip.Add(Row(Transcript.Thumbnail(window, item),
                Stack(Glyph(FluentIcons.Dismiss20Regular)).Style(ButtonStyles.Subtle)
                    .AccessibleName("Remove " + item.Name).Focusable()
                    .Clickable(() => attachments.Value = attachments.Peek().Where(i => i != item).ToArray()))
                .AlignItems(Align.Center).Gap(2));
        }
        return ScrollView(strip, ScrollAxes.Horizontal).Height(60);
    }
}
