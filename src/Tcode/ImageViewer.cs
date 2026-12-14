using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using Fuju.Imaging;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

internal readonly record struct ImageTransferProgress(long Received, long? Total, Size? Dimensions, string? Mime)
{
    internal ImageTransferProgress Receive(int count)
    {
        if (Total is { } length && count > length - Received) throw new InvalidDataException("original exceeded its length");
        return this with { Received = checked(Received + count) };
    }

    internal void VerifyComplete()
    {
        if (Total is { } length && Received != length) throw new EndOfStreamException("original ended short");
    }
}

public sealed partial class Workspace
{
    private enum ImageTransferState { None, Loading, Decoding, Complete, Cancelled, Failed }

    private static ImageSource DecodeViewerImage(ReadOnlyMemory<byte> bytes, string? mime = null)
    {
        ReadOnlySpan<byte> header = bytes.Span;
        if (header.StartsWith(System.Text.Encoding.UTF8.Preamble)) header = header[3..];
        while (!header.IsEmpty && header[0] is 9 or 10 or 13 or 32) header = header[1..];
        if (mime == "image/svg+xml" || header.StartsWith("<"u8))
            return SvgSource.FromBytes(bytes);
        return ImageSource.FromBytes(bytes);
    }

    private static async Task<ImageSource> ReadOriginalImage(Connection machine, JsonObject original, CancellationToken cancel,
        Action<ImageTransferProgress> report)
    {
        var buffer = new MemoryStream();
        string? mime = null;
        await machine.CopyOriginalAsync(original, buffer, cancel, status =>
        {
            mime = status.Mime;
            report(status);
        }).ConfigureAwait(false);
        return DecodeViewerImage(buffer.GetBuffer().AsMemory(0, checked((int)buffer.Length)), mime);
    }

    private static JsonObject OriginalFile(string path) => new() { ["type"] = "file", ["path"] = path };
    private static JsonObject OriginalItem(string session, string item, int index) =>
        new() { ["type"] = "item", ["session_id"] = session, ["item_id"] = item, ["image_index"] = index };

    internal void OpenImage(string title, ImageSource? preview, JsonObject? original = null, ImageSource? vectorFallback = null)
    {
        if (WindowHost is not { } host || conversationScope is not { IsDisposed: false } workspaceScope) return;
        string imageHost = HostId;
        var modal = new Fuju.Scope(workspaceScope, this);
        Node? layer = null;
        CancellationTokenSource? active = null;
        CancellationTokenRegistration lifetime = default;
        ImageViewerStage? stage = null;
        var transfer = new Signal<ImageTransferState>(ImageTransferState.None);
        var progress = new Signal<ImageTransferProgress>(default);
        var failure = new Signal<string>("");
        bool closed = false;
        string Label(string key) => L("image_viewer." + key);

        void Cancel()
        {
            if (active == null && transfer.Value != ImageTransferState.Decoding) return;
            if (transfer.Value == ImageTransferState.Decoding) stage?.DiscardOriginal();
            active?.Cancel();
            active = null;
            transfer.Value = ImageTransferState.Cancelled;
            stage?.Transfer(false);
        }

        void Close()
        {
            if (closed) return;
            closed = true;
            Cancel();
            lifetime.Dispose();
            if (layer != null) host.RemoveOverlay(layer);
            modal.Dispose();
        }

        async Task ReadOriginal()
        {
            if (original == null || closed) return;
            Cancel();
            if (imageHost != HostId || connection is not { Closed: false } machine)
            {
                failure.Value = Label("load_failed");
                transfer.Value = ImageTransferState.Failed;
                return;
            }
            var read = CancellationTokenSource.CreateLinkedTokenSource(Unmounted);
            active = read;
            progress.Value = default;
            transfer.Value = ImageTransferState.Loading;
            stage!.Transfer(true);
            try
            {
                var image = await ReadOriginalImage(machine, original, read.Token, status =>
                {
                    window.Post(() =>
                    {
                        if (active != read || closed) return;
                        progress.Value = status;
                        stage.Transfer(true, status.Dimensions);
                    });
                }).ConfigureAwait(false);
                window.Post(() =>
                {
                    read.Dispose();
                    if (active != read || closed) return;
                    active = null;
                    stage.SetOriginal(image);
                    transfer.Value = ImageTransferState.Decoding;
                });
            }
            catch (Exception exception)
            {
                window.Post(() =>
                {
                    read.Dispose();
                    if (closed || active != read) return;
                    active = null;
                    stage.Transfer(false);
                    transfer.Value = exception is OperationCanceledException || machine.Closed
                        ? ImageTransferState.Cancelled : ImageTransferState.Failed;
                    failure.Value = exception.Message;
                });
            }
        }

        modal.Run(() =>
        {
            stage = new ImageViewerStage(window, preview, Close);
            float target = Design.Compact ? 44 : 24, inset = Design.Compact ? 16 : 8;
            Node Action(string icon, string label, Action activate, Func<bool>? available = null)
            {
                var button = Design.IconButton(icon, Label(label), activate, Design.Compact ? 16 : 14, target).Focusable()
                    .TestId("image-viewer-" + icon);
                if (available != null) button.Enabled(available).Opacity(() => available() ? 1 : .5f);
                return button;
            }
            Node Toolbar()
            {
                var safe = window.SafeAreaInsets;
                window.Post(() => { if (!closed) stage.DecodeChanged(); });
                var titleBar = Row(Text(title).FontWeight(500).FontSize(16).MaxLines(1).MinWidth(0).Grow(),
                    Action("zoom-out", "zoom_out", () => stage.Change(1 / ImageViewerStage.Step), () => stage.Zoomed.Value),
                    Row(Text(() => stage.Percent.Value is { } percent ? percent + "%" : "").FontSize(12).Color(Design.Muted))
                        .Width(48).Justify(Justify.Center),
                    Action("zoom-in", "zoom_in", () => stage.Change(ImageViewerStage.Step), () => !stage.AtLimit.Value),
                    Dynamic(() => stage.Zoomed.Value ? Action("minimize-2", "fit", stage.Fit)
                        : Action("maximize-2", "actual_size", stage.Actual, () => stage.CanShowActual.Value)),
                    Action("close", "close", Close)).Gap(4).AlignItems(Align.Center).Height(51).Padding(Math.Max(inset, Design.TrafficInset), 0, inset, 0);
                var toolbar = Column(titleBar, Spacer().Height(1).Background(Design.Border)).AlignItems(Align.Stretch)
                    .Background(Design.Popover).TestId("image-viewer-toolbar");
                return Column(toolbar).Padding(safe.Start, safe.Top, safe.End, 0).AlignItems(Align.Stretch);
            }
            var placeholder = Dynamic(() =>
            {
                var state = stage.Picture.LoadState;
                window.Post(() => { if (!closed) stage.DecodeChanged(); });
                var phase = transfer.Value;
                if (phase == ImageTransferState.Decoding && state is ImageLoadState.Loaded or ImageLoadState.Failed)
                {
                    var picture = stage.Picture;
                    window.Post(() =>
                    {
                        if (closed || transfer.Value != ImageTransferState.Decoding || picture != stage.Picture) return;
                        stage.Transfer(false);
                        if (picture.LoadState == ImageLoadState.Loaded)
                        {
                            transfer.Value = ImageTransferState.Complete;
                            _ = stage.RevealOriginal();
                        }
                        else if (picture.LoadState == ImageLoadState.Failed)
                        {
                            failure.Value = picture.LoadError?.Message ?? Label("load_failed");
                            stage.DiscardOriginal();
                            transfer.Value = ImageTransferState.Failed;
                        }
                    });
                }
                if (state == ImageLoadState.Loaded || stage.HasPreview) return Spacer();
                if (state == ImageLoadState.Failed && stage.Picture.LoadError is ImageDecodeException && vectorFallback is { } vector)
                {
                    vectorFallback = null;
                    window.Post(() => { if (!closed) stage.Picture.ImageSource = vector; });
                    return Fuju.Fluent.FluentUI.ProgressRing().Width(16).Height(16);
                }
                string? message = transfer.Value switch
                {
                    ImageTransferState.Failed => failure.Value,
                    ImageTransferState.Cancelled => Label("cancelled"),
                    _ when state == ImageLoadState.Failed => Label("load_failed"),
                    _ => null
                };
                if (message != null) return Text(message).FontSize(14).Color(Design.Muted);
                return original == null || !IsLocalHost ? Fuju.Fluent.FluentUI.ProgressRing().Width(16).Height(16) : Design.Icon("image", 16);
            }).AlignSelf(Align.Center, Align.Center);
            var bottom = Dynamic(() =>
            {
                Node contents;
                if (transfer.Value is ImageTransferState.Loading or ImageTransferState.Decoding && !IsLocalHost)
                {
                    string Progress()
                    {
                        var status = progress.Value;
                        return status.Total is { } total ? Label("progress").Replace("%{received}", status.Received.ToString())
                            .Replace("%{total}", total.ToString()) : Label("connecting");
                    }
                    contents = Row(Text(Progress).FontSize(12).Color(Design.Muted).Wrap().MinWidth(0), SubtleButton(Label("cancel"), Cancel))
                        .Gap(8).AlignItems(Align.Center);
                }
                else if (transfer.Value is ImageTransferState.Cancelled or ImageTransferState.Failed)
                    contents = SubtleButton(Label("retry"), () => _ = ReadOriginal());
                else return Spacer();
                var safe = window.SafeAreaInsets;
                var card = Row(contents).Justify(Justify.Center).AlignItems(Align.Center).Padding(8)
                    .Background(Design.Popover).CornerRadius(14).Border(1, Design.Border);
                return Column(card).AlignItems(Align.Stretch).Padding(safe.Start + 16, 0, safe.End + 16, safe.Bottom + 16);
            }).AlignSelf(Align.Stretch, Align.End);
            layer = Stack(stage.AlignSelf(Align.Stretch, Align.Stretch), placeholder,
                Dynamic(Toolbar).AlignSelf(Align.Stretch, Align.Start),
                bottom).Background(Design.Scrim).Font(Design.Sans).Foreground(Design.Ink)
                .Focusable().FocusScope(contain: true).Role(SemanticRole.Dialog).AccessibleName(title).TestId("image-viewer")
                .OnPointerReleased(e => stage.EndPointer(e.Event.PointerId))
                .OnKeyDown(e =>
                {
                    if (e.Key == Key.Escape) Close();
                    else if (e.Key == '+' || e.Key == '=') stage.Change(ImageViewerStage.Step);
                    else if (e.Key == '-') stage.Change(1 / ImageViewerStage.Step);
                    else if (e.Key == '0') stage.Fit();
                    else if (e.Key == '1') stage.Actual();
                    else return;
                    e.Handled = true;
                });
            host.ShowOverlay(layer, modal: true);
            layer.Focus();
            lifetime = Unmounted.Register(() => window.Post(Close));
            if (original != null) _ = ReadOriginal();
        });
    }
}
