using Fuju;
using Fuju.Input;
using static Fuju.UI;
using static Fuju.Fluent.FluentColors;

namespace Tcode;

internal sealed partial class Shell
{
    private void Submit()
    {
        var text = draft.Peek().Trim();
        var images = attachments.Peek();
        if (text.Length == 0 && images.Length == 0) return;
        if (profile.Peek() is { Provider: Harness.Acp, Executable: null })
        {
            error.Value = "Configure your ACP executable in Settings first.";
            Navigate(Page.Settings);
            return;
        }
        draft.Value = "";
        attachments.Value = [];
        if (selected.Peek() == Guid.Empty)
        {
            var id = workspace.Create(project.Peek(), profile.Peek(), text, images);
            Select(project.Peek(), id);
        }
        else workspace.Send(selected.Peek(), text, images);
    }

    private Node Chat() => Column(
        Show(() => rename.Value, Rename),
        transcript.Build(),
        Dynamic(Decision),
        Show(() => queued.Value.Length != 0, () => ScrollView(Dynamic(Queue)).MaxHeight(100)),
        Column(
            Show(() => attachments.Value.Length > 0, () => Dynamic(Attached)),
            TextArea(() => draft.Value, value => draft.Value = value)
                .Placeholder("Ask your agent…").AccessibleName("Message").TestId("prompt")
                .Height(82).OnKeyDown(e =>
                {
                    if (e.Key == NamedKey.Enter && (e.Modifiers & (KeyModifiers.Control | KeyModifiers.Meta)) != 0)
                    {
                        Submit();
                        e.Handled = true;
                    }
                }),
            Row(Stack(Glyph(FluentIcons.Attach20Regular)).Style(ButtonStyles.Subtle).AccessibleName("Attach images")
                    .ToolTip("Attach images").Focusable().Clickable(() => _ = Attach(Unmounted)).TestId("attach"),
                Stack(Dynamic(AgentSelector)).Grow().MinWidth(0),
                Show(() => busy.Value, () => Button("Stop", () => workspace.Stop(selected.Peek())).TestId("stop")),
                Dynamic(() => AccentButton(busy.Value ? "Queue" : "Send", Submit)
                    .Enabled(() => attachments.Value.Length > 0 || !string.IsNullOrWhiteSpace(draft.Value)).TestId("send")))
                .AlignItems(Align.Center).Gap(6))
            .AlignItems(Align.Stretch).Gap(10).Padding(12)
            .Background(CardBackgroundFillColorDefault).Border(1, CardStrokeColorDefault).CornerRadius(10),
        Row(Glyph(FluentIcons.Folder20Regular), Caption(FolderName(project.Peek())).MaxLines(1).Grow().MinWidth(0).ToolTip(project.Peek()),
            Show(() => !narrow.Value, () => Caption("Ctrl / ⌘ + Enter to send")))
            .AlignItems(Align.Center).Gap(6).Padding(4, 0))
        .AlignItems(Align.Stretch).Grow().MinHeight(0).Gap(8).Padding(14, 10);

    private Node AgentSelector()
    {
        string label = Profile.Name(profile.Value.Provider);
        if (selected.Value != Guid.Empty)
            return Row(Glyph(FluentIcons.Bot20Regular), Text(label).MaxLines(1),
                Caption(profile.Value.Model ?? "").MaxLines(1).MinWidth(0)).Gap(6).AlignItems(Align.Center);
        var agents = Enum.GetValues<Harness>();
        return ComboBox(() => Profile.Name(profile.Value.Provider), name =>
        {
            var provider = agents.First(a => Profile.Name(a) == name);
            profile.Value = workspace.Snapshot().Data.Resolve(provider);
        }, agents.Select(Profile.Name).ToArray()).AccessibleName("Agent").MaxWidth(180).TestId("choose-agent");
    }

    private Node Rename()
    {
        var name = new Signal<string>(state.Data.Find(selected.Peek())?.Title ?? "");
        void Save()
        {
            workspace.Rename(selected.Peek(), name.Peek());
            rename.Value = false;
        }
        return Row(TextField(() => name.Value, v => name.Value = v).AccessibleName("Thread name")
                .OnKeyDown(e => { if (e.Key == NamedKey.Enter) Save(); }).Grow().MinWidth(0),
            Button("Save", Save), SubtleButton("Cancel", () => rename.Value = false)).Gap(6);
    }

    private Node? Decision()
    {
        if (permission.Value is not { } request) return null;
        var id = selected.Value;
        return Column(Text("Permission requested").TextStyle(FluentTextStyles.BodyStrong),
            ScrollView(Text(request.Description).Wrap().Selectable()).MaxHeight(144),
            Row(Button("Deny", () => workspace.Respond(id, request.Id, false)),
                AccentButton("Allow once", () => workspace.Respond(id, request.Id, true))).Gap(8))
            .Gap(8).Padding(12).AlignItems(Align.Stretch).CornerRadius(8)
            .Background(SystemFillColorCautionBackground).Border(1, CardStrokeColorDefault);
    }

    private Node Queue()
    {
        Guid id = selected.Value;
        var items = Column().Gap(4).AlignItems(Align.Stretch);
        foreach (var msg in queued.Value)
        {
            items.Add(Row(Text(msg.Text.Length > 0 ? msg.Text : msg.Images?.FirstOrDefault()?.Name ?? "Image").MaxLines(1).Grow().MinWidth(0),
                Show(() => !busy.Value, () => Button("Send", () => workspace.Dequeue(id, msg.Id, true))),
                SubtleButton("Remove", () => workspace.Dequeue(id, msg.Id, false)))
                .Gap(6).AlignItems(Align.Center));
        }
        return items;
    }
}
