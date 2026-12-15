using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

internal sealed partial class ConversationLog
{
    internal JsonNode? ChildAnswer(string child, string request) =>
        timeline.ChildAnswers.GetValueOrDefault((child, request));
}

public sealed partial class Workspace
{
    private static readonly Lazy<string> ReportReminder = new(() =>
    {
        using var text = new StreamReader(typeof(Workspace).Assembly.GetManifestResourceStream("Tcode.ReportReminder")!);
        return text.ReadToEnd().Trim();
    });

    private Node? HostMessage(ConversationEntry entry)
    {
        if (entry.Origin == "human") return null;
        string text = entry.Text;
        Node? node = null;
        if (ChildNotice.Parse(text) is { } children)
            node = Column(children.Select(ChildCard).ToArray()).Gap(8).AlignItems(Align.Stretch);
        else if (WatchNotice.Parse(text) is { } change) node = PullUpdate(change, text);
        else if (text.StartsWith("[tcode]") && text.Trim() == ReportReminder.Value)
            node = ChatDisclosure(L("chat.report_reminder"), () => LinkedMarkdown(text));
        else if (text.StartsWith("[control] "))
        {
            string[] updates = text.Split("\n\n");
            if (updates.All(update => update.StartsWith("[control] ")))
                node = Column(updates.Select(update => ControlUpdate(update[10..])).ToArray()).Gap(8).AlignItems(Align.Stretch);
        }
        if (node == null) return null;
        if (entry.Kind is "steer_requested" or "steer_accepted") node = Column(node,
            Text(L(entry.Kind == "steer_requested" ? "chat.steering" : "chat.steered")).FontSize(12).Color(Design.Muted)).Gap(4);
        return node.ContextMenu(CopyMenu(text).ToArray());
    }

    private Node ControlUpdate(string text)
    {
        int mark = text.IndexOf(" (", StringComparison.Ordinal);
        if (!text.StartsWith("thread ") || mark <= 7 || ThreadAnchor.Parse("tcode-thread://" + text[7..mark]) is not { } actor)
            return Text(text).Wrap().Selectable();
        byte[] bytes = Encoding.UTF8.GetBytes(text[(mark + 2)..]);
        try
        {
            var title = new Utf8JsonReader(bytes);
            if (!title.Read() || title.TokenType != JsonTokenType.String || title.BytesConsumed >= bytes.Length ||
                bytes[(int)title.BytesConsumed] != ')') return Text(text).Wrap().Selectable();
            string label = OptionalValue(title.GetString() ?? "") ?? actor.Thread;
            if (actor.Machine != null) label += " · " + GroupMachineTitle(actor.Machine);
            string body = Encoding.UTF8.GetString(bytes.AsSpan((int)title.BytesConsumed + 1)).TrimStart();
            return ChatPanel(Column(SubtleButton(label, () => _ = OpenThreadAnchor(actor, beside: true)).AlignSelf(Align.Start),
                Text(body).Wrap().Selectable()).Gap(4));
        }
        catch (JsonException) { return Text(text).Wrap().Selectable(); }
    }

    private Node PullUpdate(WatchNotice update, string text)
    {
        string number = update.Number.ToString();
        var labels = update.Changes.Select(kind => L("pull_requests.kind_" + kind));
        string title = L(update.Changes.Count == 0 ? "pull_requests.update_title" : "pull_requests.update_label")
            .Replace("%{number}", number).Replace("%{kinds}", string.Join(" · ", labels));
        var key = Elements(SessionMeta?["pull_requests"]).FirstOrDefault(link =>
            Field(link["key"], "number") == number && Field(link, "source") != "dismissed")?["key"];
        var body = Column(ChatDisclosure(title, () => Text(text).Wrap().Selectable()));
        if (key != null) body.Add(SubtleButton(L("pull_requests.record_open"), () =>
        {
            if (!IsToolOpen("pull_requests")) OpenTool("pull_requests");
            _ = ReadPullRequest(key);
        }).AlignSelf(Align.Start));
        return ChatPanel(body);
    }

    private Node ChildCard(ChildNotice callback)
    {
        var actor = callback.Actor;
        string title = OptionalValue(callback.Title) ?? actor.Thread;
        if (actor.Machine != null) title += " · " + GroupMachineTitle(actor.Machine);
        string Label(string key) => L("chat.callback_card." + key);
        var header = Row(Design.Icon("bot", 15),
            SubtleButton(title, () => _ = OpenThreadAnchor(actor, beside: true)).TestId("callback-origin-" + actor.Thread).MinWidth(0),
            Spacer().Grow(), CopyMessage(callback.Body)).Gap(6).AlignItems(Align.Center);
        var card = Column(header).AlignItems(Align.Stretch).Gap(6);
        if (callback.Request != null) card.Add(Dynamic(() => ChildDecision(callback)));
        else
        {
            var expanded = new Signal<bool>(false);
            string state = callback.State is "reported" or "updated" or "unreported" or "failed" or "completed"
                ? Label(callback.State) : callback.State;
            card.Add(Text(state).FontSize(12).Color(callback.State == "failed" ? Design.Negative : Design.Muted));
            string body = OptionalValue(callback.Body.Trim()) ?? L("chat.orchestrate_callback_empty");
            if (body.Length <= 320 && body.Count(ch => ch == '\n') < 6) card.Add(LinkedMarkdown(body));
            else
            {
                card.Add(Dynamic(() => expanded.Value ? LinkedMarkdown(body) : Text(body).Wrap().Selectable().MaxLines(5)));
                card.Add(Dynamic(() => SubtleButton(Label(expanded.Value ? "show_less" : "show_all"),
                    () => expanded.Value = !expanded.Value).AlignSelf(Align.Start)));
            }
        }
        return ChatPanel(card);
    }

    private Node ChildDecision(ChildNotice notice)
    {
        _ = ConversationControlsRevision;
        string child = notice.Actor.Thread, request = notice.Request!;
        string Label(string key) => L("chat.callback_card." + key);
        Transcript();
        var answer = notice.Actor.Machine == null ? conversationLog.ChildAnswer(child, request) : null;
        bool approval = notice.State == "approval";
        var live = notice.Actor.Machine == null && answer == null ? PendingRequest(child, request, approval) : null;
        string state = answer == null && (live != null || notice.Actor.Machine != null || SessionStatus == null)
            ? notice.State : approval ? "asked_approval" : "asked_question";
        var body = Column(Text(Label(state)).FontSize(12).Color(Design.Muted)).AlignItems(Align.Stretch).Gap(4);
        if (live != null)
            body.Add(SubtleButton(Label("show_request"), () => RevealRequest(child, request))
                .AlignSelf(Align.Start).TestId("callback-request-" + child + "/" + request));
        else
        {
            if (notice.Body.Length > 0) body.Add(Text(notice.Body).Wrap().Selectable());
            if (answer != null)
                foreach (var line in notice.Settled(answer, locale)) body.Add(Text(line).Wrap().Selectable());
            else if (notice.Actor.Machine is { } machine)
                body.Add(Text(L("machines.dispatch.answer_there").Replace("%{machine}", GroupMachineTitle(machine))).Wrap());
            else if (SessionStatus != null) body.Add(Text(Label("no_longer_pending")).FontSize(13).Color(Design.Muted).Wrap());
        }
        return body;
    }
}
