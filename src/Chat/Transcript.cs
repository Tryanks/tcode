using Fuju;
using Fuju.Animation;
using Fuju.Fluent;
using Fuju.Imaging;
using Fuju.Markdown;
using static Fuju.Fluent.FluentUI;
using static Fuju.Markdown.MarkdownUI;
using static Fuju.UI;

namespace Tcode;

internal sealed class Transcript(AppWindow window) : IDisposable
{
    private sealed class Entry(Message message)
    {
        public readonly Guid Id = message.Id;
        public readonly string Role = message.Role;
        public readonly Signal<string> Content = new(message.Text);
        public readonly AgentImage[]? Images = message.Images;
        public readonly Signal<bool> Expanded = new(false);
        public readonly Signal<bool> Streaming = new(false);
    }

    private readonly Signal<Entry[]> entries = new([]);
    private readonly Signal<bool> running = new(false);
    private readonly Signal<int> jump = new(0);
    private Effect? follow;

    public void Update(IReadOnlyList<Message> messages, bool busy)
    {
        Entry[] previous = entries.Peek();
        Entry[] next = messages.Count == previous.Length ? previous : new Entry[messages.Count];
        for (int i = 0; i < messages.Count; i++)
        {
            Message source = messages[i];
            if (i < previous.Length && previous[i].Id == source.Id && previous[i].Role == source.Role &&
                previous[i].Images == source.Images)
            {
                next[i] = previous[i];
                next[i].Content.Value = source.Text;
            }
            else
            {
                if (next == previous)
                    next = (Entry[])previous.Clone();
                next[i] = new Entry(source);
            }
            next[i].Streaming.Value = busy && i == messages.Count - 1;
        }

        running.Value = busy;
        if (next == previous) return;
        entries.Value = next;
        if (next.Length > 0 && (previous.Length == 0 || next[0] != previous[0] || next[^1].Role == "user"))
            jump.Value = jump.Peek() + 1;
    }

    public Node Build()
    {
        var list = List(() => entries.Value, entry => entry, Render)
            .Gap(18).EstimatedItemSize(104).Overscan(250).SelectionArea().Grow().TestId("messages");
        void ToEnd()
        {
            if (list.Count > 0) list.ScrollToIndex(list.Count - 1, ScrollAlignment.End);
        }

        int seen = -1;
        float previousEnd = 0;
        follow?.Dispose();
        follow = Effect.Start(() =>
        {
            float end = list.MaxScrollOffset.Y;
            float offset = list.ScrollOffset.Y;
            int request = jump.Value;
            if (list.Count > 0 && list.ViewportSize.Height > 0 &&
                (seen != request || end > previousEnd && offset >= previousEnd - 1))
            {
                seen = request;
                ToEnd();
            }
            previousEnd = end;
        });

        return Column(
                Stack(list, Show(() => entries.Value.Length == 0, Introduction),
                    Show(() => list.MaxScrollOffset.Y - list.ScrollOffset.Y > 80,
                        () => Row(Button("Jump to latest", ToEnd)).Padding(0, 8).AlignSelf(Align.Center, Align.End)))
                    .Grow().MinHeight(0).AlignItems(Align.Stretch),
                Show(() => running.Value, () =>
                    Row(ProgressRing().Width(14).Height(14), Caption(() => "Working…"))
                        .AlignItems(Align.Center).Gap(8).Padding(8, 6)))
            .Grow().MinHeight(0).AlignItems(Align.Stretch).Padding(8, 10);
    }

    private static Node Introduction() => Column(
            Icon(FluentIcons.ChatSparkle48Regular).Width(44).Height(44).Color(FluentColors.AccentTextFillColorPrimary),
            Text("What are you working on?").TextStyle(FluentTextStyles.Subtitle).Wrap().TextAlign(TextAlignment.Center),
            Text("Ask your agent to explore the project, plan a change or review a diff.")
                .Color(FluentColors.TextFillColorSecondary).MaxWidth(340).Wrap().TextAlign(TextAlignment.Center))
        .Gap(12).Padding(16).AlignItems(Align.Center).Justify(Justify.Center);

    private Node Render(Entry entry)
    {
        string Content() => entry.Content.Value;
        string ToolTitle()
        {
            var line = entry.Content.Peek().AsSpan().TrimStart();
            int end = line.IndexOfAny('\r', '\n');
            if (end >= 0) line = line[..end];
            if (line.Length <= 52) return $"Tool · {line}";
            int limit = char.IsHighSurrogate(line[51]) ? 51 : 52;
            return $"Tool · {line[..limit]}…";
        }
        Node Answer() => Markdown(Content, () => entry.Streaming.Value)
            .Reveal(TextEffects.Fade(Motion.Milliseconds(160), TimeSpan.FromMilliseconds(8), TextEffectUnit.Word))
            .Pacing(MarkdownPacing.Smooth(300));

        Node body = entry.Role switch
        {
            "assistant" => Column(
                Row(Icon(FluentIcons.Bot20Regular).Width(20).Height(20).Color(FluentColors.AccentTextFillColorPrimary),
                    Text("Agent").TextStyle(FluentTextStyles.BodyStrong), Spacer().Grow(), Copy(entry))
                    .AlignItems(Align.Center).Gap(8), Answer()).Gap(6).AlignItems(Align.Stretch),
            "user" => Prompt(entry),
            "thinking" or "tool" => Expander(entry.Role == "thinking" ? "Reasoning" : ToolTitle(),
                () => Column(entry.Role == "thinking" ? Answer() : Text(Content).Wrap(),
                        Copy(entry).AlignSelf(Align.End))
                    .Gap(8).AlignItems(Align.Stretch),
                () => entry.Expanded.Value, value => entry.Expanded.Value = value),
            "error" => Dynamic(() => InfoBar(InfoBarSeverity.Error, "Agent error", Content(), action: Copy(entry))),
            _ => Caption(Content)
        };

        return Column(body).Padding(8, 2).AlignItems(Align.Stretch);
    }

    private Node Prompt(Entry entry)
    {
        var prompt = Column().Gap(10).Padding(16, 12).CornerRadius(12)
            .Background(FluentColors.CardBackgroundFillColorDefault)
            .Border(1, FluentColors.CardStrokeColorDefault).MaxWidth(640).AlignSelf(Align.End);
        if (entry.Images is { Length: > 0 } images)
        {
            var previews = Wrap().Gap(8, 8);
            foreach (var image in images)
                previews.Add(Thumbnail(window, image, 92));
            prompt.Add(previews);
        }
        prompt.Add(Show(() => entry.Content.Value.Length > 0,
            () => Text(() => entry.Content.Value).Wrap().TextStyle(FluentTextStyles.Body)));
        return prompt;
    }

    internal static Node Thumbnail(AppWindow window, AgentImage? image, float size = 54)
    {
        static Node Missing() => Stack(Icon(FluentIcons.ImageOff20Regular).Width(22).Height(22))
            .AlignItems(Align.Center).AccessibleName("Image unavailable");
        var frame = Stack().Width(size).Height(size).CornerRadius(6).Clip()
            .Border(1, FluentColors.CardStrokeColorDefault).Background(FluentColors.SubtleFillColorSecondary);
        if (image?.Data is not { Length: > 0 } bytes)
        {
            frame.Add(Missing());
            return frame;
        }

        string name = string.IsNullOrWhiteSpace(image.Name) ? "Attachment" : image.Name;
        var source = ImageSource.FromBytes(bytes);
        var thumbnail = Image(source).Stretch(Stretch.UniformToFill)
            .ErrorContent(_ => Missing()).Width(size).Height(size);
        frame.Add(thumbnail);
        return frame.AccessibleName("View " + name).ToolTip(name)
            .Enabled(() => thumbnail.LoadState == ImageLoadState.Loaded)
            .Clickable(() => _ = Dialog.Show(new ContentDialog
            {
                Title = name,
                CloseButtonText = "Close",
                Content = () =>
                {
                    float width = Math.Clamp(window.Size.Width - 104, 144, 484);
                    float height = Math.Clamp(window.Size.Height - 240, 140, 464);
                    Size natural = thumbnail.NaturalSize;
                    float scale = Math.Clamp(Math.Max(natural.Width / width, natural.Height / height), 1, 4);
                    var photo = Image(source).Width(width * scale).Height(height * scale)
                        .ErrorContent(_ => Missing()).AccessibleName(name);
                    var viewer = ScrollView(photo, ScrollAxes.Both).Width(width).Height(height).AlignSelf(Align.Center)
                        .ZoomMode(ScrollZoomMode.Enabled).ZoomRange(1 / scale, 4 / scale).ZoomFactor(1 / scale);
                    return Column(viewer, Row(
                        SubtleButton("−", () => viewer.ChangeZoom(viewer.ZoomFactor / 1.5f)).AccessibleName("Zoom out"),
                        Button("Fit", () => viewer.ChangeZoom(viewer.MinZoomFactor)),
                        SubtleButton("+", () => viewer.ChangeZoom(viewer.ZoomFactor * 1.5f)).AccessibleName("Zoom in"))
                        .AlignSelf(Align.Center).Gap(8)).Gap(8).AlignItems(Align.Stretch);
                }
            }));
    }

    private Node Copy(Entry entry) =>
        Stack(Icon(FluentIcons.Copy16Regular)).Style(ButtonStyles.Subtle).Padding(6).Width(32).Height(32)
            .AlignItems(Align.Center).AccessibleName("Copy message").ToolTip("Copy message")
            .Clickable(() =>
            {
                if (window.Clipboard is { } clipboard)
                    _ = clipboard.SetTextAsync(entry.Content.Peek()).AsTask();
            }).TestId($"copy-{entry.Id}");

    private static Node Caption(Func<string> content) =>
        Text(content).TextStyle(FluentTextStyles.Caption).Color(FluentColors.TextFillColorSecondary).Wrap();

    public void Dispose() => follow?.Dispose();
}
