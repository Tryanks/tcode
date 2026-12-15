using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private string RewindReason(JsonNode? failure, string harness)
    {
        string key = Field(failure, "reason");
        string reason = L("rewind.reason." + (key.Length == 0 ? "other" : key)).Replace("%{harness}", harness);
        return Field(failure, "detail") is { Length: > 0 } detail
            ? L("rewind.reason_detail").Replace("%{reason}", reason).Replace("%{detail}", detail) : reason;
    }

    private string RewindCount(string key, int count) =>
        L("rewind." + key + (count == 1 ? "_one" : "")).Replace("%{count}", count.ToString());

    internal static bool NoRewindFiles(JsonNode? preview) =>
        preview is JsonObject result && result["content"] is JsonObject data && Field(result, "type") switch
        {
            "refused" => Field(data, "reason") == "nothing_to_restore",
            "ready" => data["files"] is JsonObject files && files["files"] is JsonArray { Count: 0 } &&
                data["conflicts"] is null or JsonArray { Count: 0 },
            _ => false
        };

    private async Task RewindMessage(string host, string id, string key, RewindChoice choice, string mode)
    {
        var seen = LiveTurn(host, id)?.LastPromptCheckpoint;
        bool Available(string currentMode) =>
            LiveTurn(host, id) is { } log && log.LastPromptCheckpoint == seen &&
            log.RewindFor(key, SessionStatus) is { Blocked: false, Pending: false } current &&
            current.Checkpoint == choice.Checkpoint && current.Turn == choice.Turn && current.Steer == choice.Steer &&
            current.Modes.Contains(currentMode);
        if (!Available(mode)) return;
        var absolute = await AbsoluteActionTurn(host, id, key, choice.Turn);
        if (absolute == null || !Available(mode)) return;
        var (turns, started, relay) = conversationLog.RewindDetails(key);
        var rewind = SessionStatus?["rewind"];
        if (absolute == 0 && choice.Turn != 0 && relay == null && choice.Steer == null && mode != "files" &&
            !Flag(rewind, "first_turn_conversation")) return;
        string harness = relay == null ? HarnessName(SessionStatus) : HarnessName(new JsonObject
        {
            ["provider"] = Field(relay, "from_provider"),
            ["acp_agent_id"] = Field(relay["left"], "acp_agent"),
            ["requested_profile_id"] = Field(relay["left"], "profile")
        });
        string history = relay == null ? Field(rewind, "later_history") : "truncated";
        string Summary(string selected)
        {
            if (selected == "files") return L("rewind.summary.files_only");
            if (history == "branch") return L("rewind.summary.branch");
            if (choice.Steer != null) return L("rewind.summary.steer");
            string kind = relay != null ? "returns" : history == "hidden_until_next_send" ? "hidden" : "truncated";
            return RewindCount("summary." + kind, Math.Max(1, turns)).Replace("%{harness}", harness);
        }
        JsonObject Args(string selected)
        {
            var args = new JsonObject { ["session_id"] = id, ["turn"] = absolute.Value, ["mode"] = selected,
                ["checkpoint_id"] = choice.Checkpoint };
            if (seen != null) args["last_seen_checkpoint"] = seen;
            if (choice.Steer != null) args["steer"] = choice.Steer;
            return args;
        }

        var selection = new Signal<string>(mode);
        var updates = new Signal<int>(0);
        var previews = new Dictionary<string, JsonNode?>();
        bool NeedsPreview(string selected) => selected != "conversation" && choice.Preview is "files" or "conflicts";
        bool closed = false;
        async Task Check(string selected)
        {
            string? error = null;
            var preview = await Request("command", "preview_rewind", Args(selected), onError: text => error = text);
            if (closed || SessionId != id || HostId != host) return;
            previews[selected] = preview?["content"] ?? new JsonObject
            {
                ["type"] = "refused", ["content"] = new JsonObject { ["reason"] = "process_gone", ["detail"] = error }
            };
            updates.Value++;
        }
        foreach (var option in choice.Modes.Where(NeedsPreview)) _ = Check(option);

        string[] Choices()
        {
            _ = updates.Value;
            var options = choice.Modes.Where(item => !NoRewindFiles(previews.GetValueOrDefault(item))).ToArray();
            return options.Length > 0 ? options : choice.Modes;
        }
        string Selected()
        {
            var options = Choices();
            return options.Contains(selection.Value) ? selection.Value : options[0];
        }
        Node Options()
        {
            var choices = Choices();
            string Label(string item) => L("rewind.mode." + item);
            Node list = choices.Length == 1 ? Text(Label(choices[0])).Wrap() :
                RadioButtons(() => Array.IndexOf(choices, Selected()), index => selection.Value = choices[index],
                    choices.Select(Label).ToArray());
            return Column(Text(L("rewind.restore")).FontSize(12).Color(Design.Muted), list).Gap(6);
        }
        Node Details()
        {
            _ = ConversationControlsRevision;
            var selected = Selected();
            var notes = Column().Gap(6).AlignItems(Align.Stretch);
            void Note(string text) => notes.Add(Text(text).FontSize(13).Color(Design.Muted).Wrap());
            if (NeedsPreview(selected)) notes.Add(RewindPreview(previews.GetValueOrDefault(selected), harness));
            if (choice.Modes.Any(item => item != "conversation") && Choices().All(item => item == "conversation"))
                Note(L("rewind.preview.no_files"));
            if (selected != "conversation")
            {
                if (!Flag(rewind, "restores_command_edits")) Note(L("rewind.note.command_edits").Replace("%{harness}", harness));
                if (SessionStatus?["worktree"] != null) Note(L("rewind.note.worktree"));
            }
            if (Flag(SessionStatus?["activity"], "turn_running")) Note(L("rewind.note.running"));
            int queued = Elements(SessionStatus?["queued_messages"]).Count();
            if (queued > 0) Note(RewindCount("note.queued", queued));
            if (started is { } time)
            {
                int delegated = ChildToolSessions().Count(row => (long?)row["created_at"] >= time / 1000);
                if (delegated > 0) Note(RewindCount("note.delegated", delegated));
            }
            if (selected != "files") Note(L("rewind.summary.prompt_back"));
            return notes;
        }
        string? confirmed = null;
        bool submitted = await SettingsDialog(L("rewind.title"), done =>
        {
            bool Enabled()
            {
                _ = ConversationControlsRevision;
                string selected = Selected();
                return (!NeedsPreview(selected) || previews.ContainsKey(selected)) && Available(selected);
            }
            void Confirm()
            {
                if (!Enabled()) return;
                confirmed = Selected();
                done(true);
            }
            bool Changed()
            {
                _ = ConversationControlsRevision;
                return LiveTurn(host, id)?.LastPromptCheckpoint != seen;
            }
            Node ChangedNotice() => Column(Text(L("rewind.changed")).Wrap(),
                Row(SubtleButton(L("controls.close"), () => done(false))).Justify(Justify.End))
                .Gap(16).AlignItems(Align.Stretch);
            Node ConfirmButton(bool destructive) =>
                AlertButton(L("rewind.confirm"), Confirm, danger: destructive, primary: !destructive)
                    .Enabled(Enabled).TestId("rewind-confirm");
            return Show(Changed, ChangedNotice, () => Column(
                ScrollView(Column(Text(() => Summary(Selected())).Wrap(), Dynamic(Options), Dynamic(Details))
                    .AlignItems(Align.Stretch).Gap(12)).MaxHeight(Math.Max(90, window.Size.Height * .55f)),
                Row(SubtleButton(L("rewind.cancel"), () => done(false)),
                    Show(() => Selected() != "files" && history == "truncated",
                        () => ConfirmButton(true), () => ConfirmButton(false)))
                    .Justify(Justify.End).Gap(8)).Gap(16).AlignItems(Align.Stretch));
        }, compactSheet: true);
        closed = true;
        if (!submitted || confirmed == null || !Available(confirmed)) return;
        var request = Args(confirmed);
        request["client_id"] = rewindClient;
        await SendCommand("rewind_turn", request);
    }

    private Node RewindPreview(JsonNode? preview, string harness)
    {
        if (preview == null) return Row(ProgressRing().Width(14).Height(14), Text(L("rewind.preview.checking")).Wrap())
            .Gap(8).AlignItems(Align.Center);
        var data = preview["content"];
        if (Field(preview, "type") != "ready")
            return Text(L("rewind.preview.unavailable").Replace("%{reason}", RewindReason(data, harness)))
                .Color(Design.Warning).Wrap().Selectable();
        var list = Column().Gap(6).AlignItems(Align.Stretch);
        var changes = data?["files"];
        var files = Elements(changes?["files"]).ToArray();
        var conflicts = Elements(data?["conflicts"]).ToArray();
        Node Counts(JsonNode? item)
        {
            var counts = Row().Gap(5);
            if (Field(item, "insertions") is { Length: > 0 } added) counts.Add(Text("+" + added).Color(FileAdd));
            if (Field(item, "deletions") is { Length: > 0 } removed) counts.Add(Text("−" + removed).Color(Design.Negative));
            return counts;
        }
        Node PathRow(JsonNode file, Node trailing) => Row(Text(Field(file, "path"))
            .Font(CodeFont).FontSize(12).Wrap().Selectable().Grow().MinWidth(0), trailing).AlignItems(Align.Center).Gap(8);
        if (files.Length > 0)
        {
            var expanded = new Signal<bool>(false);
            list.Add(Wrap(Text(RewindCount("preview.files", files.Length)), Counts(changes),
                Dynamic(() => SubtleButton(L(expanded.Value ? "rewind.preview.hide_files" : "rewind.preview.show_files"),
                    () => expanded.Value = !expanded.Value))).Gap(8).AlignItems(Align.Center));
            list.Add(Show(() => expanded.Value, () => ScrollView(Column(files.Select(file => PathRow(file, Counts(file))).ToArray())
                .AlignItems(Align.Stretch).Gap(4)).MaxHeight(160)));
        }
        if (conflicts.Length > 0)
        {
            list.Add(Text(RewindCount("preview.conflicts", conflicts.Length)).Color(Design.Warning).Wrap());
            list.Add(ScrollView(Column(conflicts.Select(file =>
            {
                var kind = Field(file, "kind");
                var key = kind is "modified_externally" or "created_externally" or "deleted_externally" ? kind : "other";
                return PathRow(file, Text(L("rewind.preview.conflict." + key)).Color(Design.Muted).FontSize(12));
            }).ToArray()).AlignItems(Align.Stretch).Gap(4)).MaxHeight(160));
        }
        if (int.TryParse(Field(changes, "skipped_links"), out int skipped) && skipped > 0)
            list.Add(Text(L("rewind.preview.skipped_links").Replace("%{count}", skipped.ToString())).Wrap().Color(Design.Muted));
        return list;
    }
}
