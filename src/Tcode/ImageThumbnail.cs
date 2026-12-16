using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Imaging;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node ImageTile(string title, JsonObject original, float width, float height, string? embedded = null) =>
        new ImageThumbnail(this, title, original, width, height, embedded);

    private sealed class ImageThumbnail(Workspace owner, string title, JsonObject original, float width, float height,
        string? embedded, bool fitted = false, Action? redirect = null) : Component
    {
        private readonly Signal<ImageSource?> preview = new(InitialPreview(embedded));

        private static ImageSource? InitialPreview(string? encoded)
        {
            if (string.IsNullOrEmpty(encoded)) return null;
            try { return DecodeViewerImage(Convert.FromBase64String(encoded)); }
            catch (FormatException) { return null; }
        }

        protected override void OnMount()
        {
            base.OnMount();
            if (preview.Value == null) _ = Load(Unmounted);
        }

        protected override Node Build()
        {
            var contents = Dynamic(() =>
            {
                if (preview.Value is { } source)
                    return fitted ? Image(source).MaxWidth(width).MaxHeight(height) :
                        Image(source).Stretch(Stretch.UniformToFill).Width(width).Height(height);
                var icon = Design.Icon("image", 16);
                return height < 36 ? icon : Column(icon, Text(owner.L("markdown.open_image")).FontSize(12))
                    .Gap(4).AlignItems(Align.Center).Justify(Justify.Center);
            });
            var tile = Stack(contents);
            if (!fitted) tile.Width(width).Height(height).AlignItems(Align.Center)
                .Background(Design.Secondary).CornerRadius(height < 36 ? 4 : 14).Clip();
            return tile.Foreground(Design.Muted)
                .Role(SemanticRole.Button).AccessibleName(title).ToolTip(title).Focusable()
                .Clickable(redirect ?? (() => owner.OpenImage(title, preview.Value, original)));
        }

        private async Task Load(CancellationToken cancel)
        {
            bool file = Field(original, "type") == "file";
            var args = original.DeepClone().AsObject();
            args.Remove("type");
            if (file) { args["pixels"] = (int)Math.Max(width, height); args["cover"] = !fitted; }
            else { args["width"] = (int)width; args["height"] = (int)height; }
            if (!owner.Online || owner.connection is not { Closed: false } machine) return;
            JsonNode? reply;
            try { reply = await machine.RequestAsync("query", file ? "read_image_preview" : "read_item_image_preview", args, cancel).ConfigureAwait(false); }
            catch (Exception) when (cancel.IsCancellationRequested || machine.Closed) { return; }
            catch (IOException) { return; }
            if (cancel.IsCancellationRequested || reply?["content"] is not JsonValue content) return;
            try
            {
                var image = DecodeViewerImage(Convert.FromBase64String(content.ToString()));
                owner.window.Post(() => { if (!cancel.IsCancellationRequested) preview.Value = image; });
            }
            catch (FormatException) { }
        }
    }
}
