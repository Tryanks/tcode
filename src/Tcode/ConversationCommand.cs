using System.Globalization;
using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    internal static string ShortCommand(string command, int columns)
    {
        columns = Math.Max(2, columns);
        int row = 1, width = 0, end = 0, last = 0;
        var elements = StringInfo.GetTextElementEnumerator(command);
        while (elements.MoveNext())
        {
            int index = elements.ElementIndex;
            string cluster = elements.GetTextElement();
            bool lineBreak = cluster is "\n" or "\r\n";
            int scalar = Rune.GetRuneAt(cluster, 0).Value;
            int cells = scalar is >= 0x1100 and <= 0x115f or >= 0x2e80 and <= 0xa4cf or >= 0xac00 and <= 0xd7a3
                or >= 0xf900 and <= 0xfaff or >= 0xff01 and <= 0xff60 or >= 0x1f300 and <= 0x1faff
                or >= 0x20000 and <= 0x3fffd || cluster.Contains('\ufe0f') ? 2 : 1;
            if (lineBreak || width + cells > columns)
            {
                if (row == 4)
                {
                    end = width >= columns ? last : index;
                    if (width < columns)
                        while (end > 0 && command[end - 1] is '\r' or '\n') end--;
                }
                if (++row > 5) return command[..end] + "…";
                width = 0;
            }
            if (!lineBreak)
            {
                width += cells;
                last = index;
            }
        }
        return command;
    }

    private sealed class CommandState(ConversationEntry first)
    {
        internal readonly ConversationEntry Initial = first;
        internal readonly Signal<ConversationEntry> Live = new(first);
    }

    private Dictionary<string, CommandState> commandCards = [];
    private string commandSession = "";

    private ConversationEntry PresentCommand(ConversationEntry entry, Dictionary<string, CommandState> next)
    {
        if (entry.Kind != "command_execution") return entry;
        if (!commandCards.TryGetValue(entry.Key, out var state) || commandSession != SessionId ||
            Field(state.Initial.Data, "command") != Field(entry.Data, "command") ||
            Field(state.Initial.Data, "status") != Field(entry.Data, "status") ||
            state.Initial.Background != entry.Background || state.Initial.Turn != entry.Turn)
            state = new(entry);
        else state.Live.Value = entry;
        next.Add(entry.Key, state);
        return state.Initial;
    }

    private bool LiveCommand(ConversationEntry entry)
    {
        _ = ConversationControlsRevision;
        return entry.Kind == "command_execution" && !entry.Background && SessionStatus?["running_turn"] != null &&
            Field(entry.Data, "status") == "in_progress" && !Flag(Settings, "live_command_panel_disabled");
    }

    private Node ShellCommand(JsonNode data, Signal<int> columns)
    {
        var command = Field(data, "command");
        var expanded = new Signal<bool>(false);
        string Preview()
        {
            _ = ConversationControlsRevision;
            return (bool?)Settings?["shorten_long_commands"] == false ? command : ShortCommand(command, columns.Value);
        }
        var main = Text(() => expanded.Value ? command : Preview()).Font(CodeFont).Wrap().Selectable().Grow().MinWidth(0);
        var header = Row(main, CopyMessage(() => command, label: "chat.copy_command")).AlignItems(Align.Start).Gap(8);
        return Column(header, Show(() => Preview() != command, () =>
            Dynamic(() => SubtleButton(L(expanded.Value ? "tools.show_less" : "chat.callback_card.show_all"),
                () => expanded.Value = !expanded.Value).AlignSelf(Align.Start)))).Gap(4).AlignItems(Align.Stretch);
    }

    private Node ActivityDetails(ConversationEntry entry)
    {
        bool command = entry.Kind == "command_execution";
        var value = entry.Data;
        string session = SessionId, host = HostId;
        var source = command ? commandCards.GetValueOrDefault(entry.Key)?.Live : null;
        var full = new Signal<string?>(null);
        var busy = new Signal<bool>(false);
        var failure = new Signal<string>("");
        ConversationEntry Current() => source?.Value ?? entry;
        bool Matches() => host == HostId && session == SessionId && conversationLog.ItemKey(entry.ItemId) == entry.Key;
        string Raw() => command ? Current().Text : Field(value, "output");
        string TextToShow() => full.Value ?? Raw();
        async Task Read(bool copy)
        {
            if (busy.Value || host != HostId || session != SessionId) return;
            string text = TextToShow();
            if (Current().Elided != 0 && full.Value == null)
            {
                if (!Matches()) { failure.Value = L("control.anchor_missing"); return; }
                busy.Value = true;
                failure.Value = "";
                string? error = null;
                var target = new JsonObject { ["session_id"] = session, ["item_id"] = entry.ItemId };
                var response = await Request("query", "read_item_output", target, onError: reason => error = reason);
                busy.Value = false;
                if (!Matches()) return;
                if (Field(response, "type") != "item_output")
                {
                    failure.Value = L("chat.full_output_failed").Replace("%{error}", error ?? L("control.anchor_missing"));
                    return;
                }
                text = Field(response, "content");
            }
            if (!copy) full.Value = text;
            if (copy && window.Clipboard is { } clipboard) await clipboard.SetTextAsync(text);
        }
        var details = Column().Gap(6).AlignItems(Align.Stretch);
        var columns = new Signal<int>(80);
        var menu = new List<MenuEntry>();
        Node? typed = command ? null : ToolDetails(entry, TextToShow, menu);
        if (command) details.Add(ShellCommand(value, columns));
        if (typed != null) details.Add(typed);
        if (!command && value["input"] is { } input)
        {
            string contents = input.ToString();
            Node Arguments() => Row(ScrollView(Text(contents).Font(CodeFont).Wrap().Selectable()).MaxHeight(240).Grow(),
                CopyMessage(() => contents, label: "tools.copy_arguments")).Gap(6).AlignItems(Align.Start);
            details.Add(typed == null ? Arguments() : ChatDisclosure(L("tools.input"), Arguments));
            menu.Add(MenuFlyoutItem(L("tools.copy_arguments"), () =>
            {
                if (window.Clipboard is { } clipboard) _ = clipboard.SetTextAsync(contents);
            }));
        }
        var output = Row(Text(L("tools.output")).FontSize(12).Color(Design.Muted), Spacer().Grow(),
            Design.IconButton("copy", L("chat.copy_output"), () => _ = Read(true)).Enabled(() => !busy.Value && TextToShow().Length > 0));
        if (value["exit_code"] is { } exit)
            output.Add(Text(L("tools.exit_code").Replace("%{code}", exit.ToString())).Font(CodeFont)
                .Color(exit.ToString() == "0" ? Design.Muted : Design.Negative));
        if (command || TextToShow().Length > 0 || typed == null)
            details.Add(output.AlignItems(Align.Center).Gap(6));
        var ready = new Signal<bool>(false);
        var clipped = new Signal<bool>(false);
        if (command && Matches())
            details.Add(Show(() => full.Value == null, () =>
                new CommandScreen(this, session, entry.ItemId, entry.Key, columns, ready, clipped)));
        Node Original() => ScrollView(Text(TextToShow).Font(CodeFont).Wrap().Selectable()).MaxHeight(240);
        bool structured = typed != null && (Field(value["family"], "type") is "read" or "search" ||
            DescribeTool(entry).Family == "computer") && Field(value, "status") == "completed";
        details.Add(Show(() => (!ready.Value || full.Value != null) && TextToShow().Length != 0,
            () => structured ? ChatDisclosure(L("tools.show_raw"), Original) : Original()));
        if ((command || typed == null) && Field(value, "status") != "in_progress")
            details.Add(Show(() => string.IsNullOrWhiteSpace(TextToShow()), () => Text(L("tools.no_output")).Color(Design.Muted)));
        if (Field(value, "error") is { Length: > 0 } error && error != Raw())
            details.Add(Text(error).Wrap().Selectable().Color(Design.Negative));
        details.Add(Show(() => (Current().Elided != 0 || clipped.Value) && full.Value == null, () =>
            Column(Show(() => failure.Value.Length > 0, () => Text(() => failure.Value).Wrap().Selectable().Color(Design.Negative)),
                Wrap(Text(() => busy.Value ? L("chat.full_output_loading") :
                        L("chat.output_elided").Replace("%{size}", MeasuredSize(Current().Elided > 0
                            ? Current().Elided : Encoding.UTF8.GetByteCount(Raw())))).FontSize(12),
                    Button(L("chat.load_full_output"), () => Read(false)).Enabled(() => !busy.Value))
                    .Gap(8).AlignItems(Align.Center)).Gap(6)));
        if (command && value["input"] is JsonArray { Count: > 0 } lines)
        {
            details.Add(Text(L("tools.typed_input")).Color(Design.Muted));
            foreach (var line in lines) details.Add(Text("> " + line).Font(CodeFont).Wrap().Selectable());
        }
        if (value["image_reads"] is JsonArray { Count: > 0 } pictures)
        {
            var images = Wrap().Gap(8);
            for (int index = 0; index < pictures.Count; index++)
                images.Add(ImageTile(Field(value, "name") + " · " + (index + 1), OriginalItem(session, entry.ItemId, index),
                    120, 80, Field(pictures[index], "data_base64")));
            details.Add(images);
        }
        string typedOutput = Field(value["family"], "type") switch
        {
            "read" => "tools.copy_content",
            "search" => "tools.copy_results",
            _ => ""
        };
        if (typedOutput.Length != 0)
            menu.Add(MenuFlyoutItem(L(typedOutput), () => _ = Read(true), isEnabled: () => TextToShow().Length > 0));
        if (command) menu.Add(MenuFlyoutItem(L("chat.copy_command"), () =>
        {
            if (window.Clipboard is { } clipboard) _ = clipboard.SetTextAsync(Field(value, "command"));
        }));
        menu.Add(MenuFlyoutItem(L("chat.copy_output"), () => _ = Read(true), isEnabled: () => TextToShow().Length > 0));
        return ChatPanel(details).ContextMenu(menu.ToArray()).TestId("activity-detail-" + entry.ItemId);
    }
}
