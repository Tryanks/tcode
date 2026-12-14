using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node RewindDivider(string host, string id, ConversationEntry entry)
    {
        var data = entry.Data;
        string harness = HarnessName(SessionStatus);
        string checkpoint = Field(data, "checkpoint_id");
        string label = Field(data, "mode") == "files" ? L("rewind.divider.files") :
            Field(data, "later_history") == "branch" ? L("rewind.divider.branch") :
            entry.Removed.Count == 0 ? L("rewind.divider.conversation") :
            RewindCount("divider.turns", Math.Max(1, entry.RemovedTurns));
        var rows = Column().Gap(4).AlignItems(Align.Stretch);
        if (entry.Removed.Count > 0)
            rows.Add(ChatDisclosure(label, () => RemovedConversation(entry, harness)));
        else rows.Add(Text(label).FontSize(13).Wrap().Color(Design.Muted));
        if (data["incomplete"] is JsonObject incomplete)
        {
            string key = Field(data, "mode") == "files" ? "rewind.incomplete.conversation" : "rewind.incomplete.files";
            rows.Add(Text(L(key).Replace("%{reason}", RewindReason(incomplete["failure"], harness)))
                .Color(Design.Warning).Wrap().Selectable());
        }
        if (checkpoint.Length == 0 || !entry.UndoAvailable && !entry.OriginalBranch) return rows;

        var inFlight = new Signal<bool>(false);
        bool Current()
        {
            if (ViewOnly || SessionId != id || HostId != host || SessionStatus?["rewind"]?["blocked"] != null) return false;
            var current = Transcript().FirstOrDefault(item => item.Key == entry.Key);
            return current != null && Field(current.Data, "checkpoint_id") == checkpoint &&
                current.OriginalBranch == entry.OriginalBranch && current.UndoAvailable == entry.UndoAvailable;
        }
        async Task Apply()
        {
            if (inFlight.Peek() || !Current()) return;
            inFlight.Value = true;
            var args = new JsonObject { ["session_id"] = id, ["checkpoint_id"] = checkpoint };
            if (entry.UndoAvailable) await SendCommand("undo_rewind", args);
            else
            {
                var turn = await AbsoluteActionTurn(host, id, entry.Key, conversationLog.AbsoluteTurn(entry));
                if (turn.HasValue && Current())
                {
                    args["turn"] = turn;
                    await SelectResult(SendCommand("open_rewound_branch", args));
                }
            }
            inFlight.Value = false;
        }
        rows.Add(Dynamic(() =>
        {
            _ = ConversationControlsRevision;
            if (ViewOnly) return Stack();
            var status = SessionStatus?["rewind"];
            if (Field(status?["pending"], "checkpoint_id") == checkpoint && Flag(status?["pending"], "undo"))
                return Text(L("rewind.undoing")).FontSize(13).Color(Design.Muted);
            string action = !entry.UndoAvailable ? "open_branch" : entry.OriginalBranch ? "return_to_branch" : "undo";
            return SubtleButton(L("rewind." + action), () => RunInConversation(Apply)).AlignSelf(Align.Start)
                .Enabled(() => !inFlight.Value && status?["blocked"] == null).TestId("rewind-" + action);
        }));
        return rows;
    }

    private Node RemovedConversation(ConversationEntry entry, string harness)
    {
        var rows = Column().Gap(10).AlignItems(Align.Stretch);
        int work = 0;
        void Flush()
        {
            if (work == 0) return;
            rows.Add(Text(L(work == 1 ? "chat.work_log_tool_one" : "chat.work_log_tools")
                .Replace("%{count}", work.ToString())).FontSize(12).Color(Design.Muted));
            work = 0;
        }
        foreach (var removed in entry.Removed)
        {
            if (removed.Work)
            {
                work++;
                continue;
            }
            bool user = removed.Kind is "user_message" or "steer_requested" or "feedback";
            if (!user && removed.Kind is not ("assistant_message" or "plan" or "plan_mode_entered")) continue;
            string text = Field(removed.Content, removed.Kind switch
            {
                "plan" => "markdown", "plan_mode_entered" => "reason", _ => "text"
            }).Trim();
            if (text.Length == 0) continue;
            Flush();
            rows.Add(Column(Text(user ? L("rewind.you") : harness).FontSize(12).Color(Design.Muted),
                Text(text).Wrap().Selectable()).Gap(2).AlignItems(Align.Stretch));
        }
        Flush();
        return ChatPanel(ScrollView(rows).MaxHeight(320));
    }
}
