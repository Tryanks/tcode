using System.Text.Json.Nodes;
using Fuju;
using Fuju.Imaging;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private readonly Dictionary<(string Id, int Pixels), Signal<ImageSource?>> projectImages = [];

    // The host resolves both a project icon selected in Settings and the iconPath in its project file.
    internal Node ProjectArtwork(JsonNode? project, float size)
    {
        Node Folder() => Design.Icon("folder", size);
        if ((bool?)project?["quick_chat"] == true) return Design.Icon("message-square", size);
        var owner = paneOwner ?? this;
        if ((string?)project?["id"] is not { } id || !owner.Online || owner.connection is not { } client)
            return Folder();
        int pixels = Math.Clamp((int)Math.Round(size * (WindowHost.Current?.Scale ?? 1)), 1, 128);
        if (!owner.projectImages.TryGetValue((id, pixels), out var artwork))
        {
            artwork = new(null);
            owner.projectImages.Add((id, pixels), artwork);
            _ = owner.LoadProjectImage(client, id, pixels, artwork);
        }
        return Show(() => artwork.Value != null, () => Image(() => artwork.Value!).Width(size).Height(size), Folder);
    }

    private async Task LoadProjectImage(Connection client, string id, int pixels, Signal<ImageSource?> target)
    {
        try
        {
            var result = await client.RequestAsync("query", "read_project_icon",
                new JsonObject { ["project_id"] = id, ["pixels"] = pixels }, Unmounted).ConfigureAwait(false);
            if ((string?)result?["type"] != "file_bytes" || (string?)result["content"] is not { } encoded) return;
            var image = ImageSource.FromBytes(Convert.FromBase64String(encoded));
            window.Post(() =>
            {
                if (Current(client) && projectImages.GetValueOrDefault((id, pixels)) == target) target.Value = image;
            });
        }
        // A project without custom artwork is represented by the original folder glyph.
        catch (Exception ex) when (ex is IOException or OperationCanceledException or InvalidOperationException or FormatException) { }
    }

    private void InvalidateArtwork(string? id = null)
    {
        foreach (var key in projectImages.Keys.Where(key => id == null || key.Id == id).ToArray())
        {
            projectImages[key].Value = null;
            projectImages.Remove(key);
        }
    }
}
