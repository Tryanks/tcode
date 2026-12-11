using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private readonly Dictionary<(string Host, string Session, string Request, string Question), QuestionAnswer> questionAnswers = [];

    private sealed class QuestionAnswer
    {
        public Signal<string> FreeText { get; } = new("");
        public Signal<string[]> Choices { get; } = new([]);
    }

    private Node PendingDecisions()
    {
        var requests = Column().Gap(6).AlignItems(Align.Stretch);
        void AddRequests(string id, JsonNode? approvals, JsonNode? questions)
        {
            foreach (var approval in Elements(approvals)) requests.Add(ApprovalPanel(id, approval));
            if (questions is not null) requests.Add(QuestionPanel(id, questions));
        }
        AddRequests(SessionId, SessionStatus?["pending_approvals"], SessionStatus?["pending_user_input"]);
        foreach (var child in Elements(SessionStatus?["child_requests"]))
            AddRequests(Field(child, "child_id"), child["approvals"], child["user_input"]);
        return requests;
    }

    private Node ApprovalPanel(string session, JsonNode request)
    {
        var kind = request["kind"];
        string key = Field(kind, "kind") switch
        {
            "exec_command" => "command_requested", "file_read" => "file_read_requested",
            "file_change" => "file_requested", "plan" => "plan_requested", _ => "tool_requested"
        };
        var panel = Column(Text(L("approval." + key)).FontWeight(600)).Gap(4).AlignItems(Align.Stretch);
        var details = new[] { Field(kind, "command"), Field(kind, "cwd"), Field(kind, "name"),
            Field(kind, "input"), Field(kind, "detail"), Field(kind, "description"), Field(request, "reason"), Field(request, "blocked_path") };
        foreach (string detail in details.Where(value => value.Length != 0))
            panel.Add(Text(detail).Font(CodeFont).Wrap().Selectable());
        if (Field(kind, "markdown") is { Length: > 0 } markdown) panel.Add(MessageMarkdown(markdown));
        if (kind?["changes"] is JsonArray changes) panel.Add(ChangedFiles(changes));
        var options = Wrap().Gap(4);
        void Decide(JsonNode? decision) => Command("respond_approval", new()
            { ["session_id"] = session, ["request_id"] = Field(request, "id"), ["decision"] = decision });
        foreach (var option in Elements(request["options"]))
        {
            string label = Field(option, "label"), id = Field(option, "id");
            options.Add(Button(label, () => Decide(new JsonObject { ["option"] = id })));
        }
        options.Add(Button(L("approval.cancel_turn"), () => Decide(JsonValue.Create("cancel"))));
        bool reviewed = Field(Scope?["content"]?["policy"], "approval") == "reviewed_only" && Field(kind, "kind") != "plan";
        if (reviewed) panel.Add(Text(L("approval.space_reviewed_only")).Wrap());
        panel.Add(options.Enabled(!ViewOnly && !reviewed));
        return panel.Padding(8);
    }

    private Node QuestionPanel(string session, JsonNode request)
    {
        var panel = Column().Gap(6).AlignItems(Align.Stretch);
        var questions = Elements(request["questions"]).ToArray();
        var answers = new List<(string Id, bool Multi, bool Optional, QuestionAnswer Answer)>();
        string requestId = Field(request, "request_id");
        foreach (var question in questions)
        {
            string id = Field(question, "id");
            bool multi = Flag(question, "multi_select");
            var key = (HostId, session, requestId, id);
            if (!questionAnswers.TryGetValue(key, out var answer))
            {
                answer = new QuestionAnswer();
                answer.FreeText.Value = Field(question, "prefill");
                questionAnswers[key] = answer;
            }
            answers.Add((id, multi, Flag(question, "optional"), answer));
            panel.Add(Text(Field(question, "header")).FontWeight(600));
            panel.Add(Text(Field(question, "question")).Wrap().Selectable());
            foreach (var option in Elements(question["options"]))
            {
                string label = Field(option, "label"), description = Field(option, "description");
                panel.Add(CheckBox(label, () => answer.Choices.Value.Contains(label), check =>
                {
                    if (multi)
                        answer.Choices.Value = check ? [..answer.Choices.Value, label] : answer.Choices.Value.Where(v => v != label).ToArray();
                    else
                    {
                        answer.Choices.Value = check ? [label] : [];
                        if (check) answer.FreeText.Value = "";
                    }
                }).AccessibleDescription(description));
            }
            panel.Add(TextField(() => answer.FreeText.Value, text =>
            {
                answer.FreeText.Value = text;
                if (!multi && text.Length != 0) answer.Choices.Value = [];
            }).Placeholder(L("userinput.custom_placeholder")).AccessibleName(Field(question, "question")));
        }
        panel.Add(Button(L("userinput.answer"), () =>
        {
            var response = new JsonObject();
            foreach (var (id, multi, _, answer) in answers)
            {
                var values = answer.Choices.Value.Concat([answer.FreeText.Value.Trim()]).Where(s => s.Length != 0).Distinct().ToArray();
                response[id] = multi
                    ? new JsonArray(values.Select(value => (JsonNode?)JsonValue.Create(value)).ToArray())
                    : JsonValue.Create(values.FirstOrDefault() ?? "");
            }
            Command("respond_user_input", new() { ["session_id"] = session, ["request_id"] = requestId, ["answers"] = response });
        }).Enabled(() => answers.All(v => v.Optional || v.Answer.Choices.Value.Length != 0 || !string.IsNullOrWhiteSpace(v.Answer.FreeText.Value))));
        return panel.Enabled(!ViewOnly).Padding(8);
    }

    private async Task ChooseFiles(string host, string session, MessageDraft draft)
    {
        if (draft.Busy.Value || connection is not { } machine) return;
        FileItem[] chosen;
        try { chosen = await FilePicker.PickFiles(cancellationToken: Unmounted); }
        catch (Exception exception) { Error = exception.Message; return; }
        if (chosen.Length == 0 || machine != connection || draft.Busy.Value) return;
        draft.Busy.Value = true;
        bool local = IsLocalHost;
        var cancel = Unmounted;
        var limit = DevicePreferences.RemoteAttachmentLimit * 1024L * 1024;
        var added = new List<MessageFile>();
        var error = "";
        try
        {
            foreach (var file in chosen)
            {
                if (local && file.LocalPath is { } path)
                    added.Add(new(file.Name, path, new FileInfo(path).Length <= 10 * 1024 * 1024, false));
                else
                {
                    var uploaded = await AttachmentUpload.Send(machine, session, file,
                        size => AllowAttachment(machine, host, session, file.Name, size, limit, cancel), cancel).ConfigureAwait(false);
                    if (uploaded != null) added.Add(uploaded);
                }
            }
        }
        catch (Exception exception) { error = exception.Message; }
        window.Post(() =>
        {
            draft.Busy.Value = false;
            foreach (var file in added)
                if (!draft.Files.Any(existing => existing.Path == file.Path)) draft.Files.Add(file);
            draft.Changes.Value++;
            if (error.Length != 0 && machine == connection && !Unmounted.IsCancellationRequested) Error = error;
        });
    }

    private Task<bool> AllowAttachment(Connection machine, string host, string session, string name, long size,
        long limit, CancellationToken cancel)
    {
        string Size(long bytes) => $"{bytes / 1024d / 1024d:0.##} MiB";
        if (size > AttachmentUpload.MaximumBytes)
            throw new IOException(L("attach.file_too_large").Replace("%{name}", name).Replace("%{limit}", Size(AttachmentUpload.MaximumBytes)));
        if (machine.Path is "local" or "lan" || size <= limit) return Task.FromResult(true);
        if (machine.Path != "direct")
            throw new IOException(L("attach.relay_rejected").Replace("%{name}", name).Replace("%{size}", Size(size)).Replace("%{limit}", Size(limit)));
        var answer = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        window.Post(async () =>
        {
            try
            {
                if (cancel.IsCancellationRequested || machine != connection || session != SessionId || host != HostId)
                {
                    answer.TrySetResult(false);
                    return;
                }
                var result = await Dialog.Show(L("attach.tunnel_title"), L("attach.tunnel_body")
                    .Replace("%{name}", name).Replace("%{size}", Size(size)), L("attach.tunnel_confirm"), close: L("settings.cancel"));
                answer.TrySetResult(result == ContentDialogResult.Primary && session == SessionId && host == HostId);
            }
            catch (Exception error) { answer.TrySetException(error); }
        });
        return answer.Task.WaitAsync(cancel);
    }

    private async Task RemoveFile(string host, string session, MessageDraft draft, MessageFile file)
    {
        if (draft.Busy.Value || host != HostId) return;
        try
        {
            if (file.Uploaded)
                await Query("discard_upload", new() { ["session_id"] = session, ["path"] = file.Path });
            draft.Files.Remove(file);
            draft.Changes.Value++;
        }
        catch (Exception exception) { Error = exception.Message; }
    }
}

internal sealed record MessageFile(string Name, string Path, bool Whole, bool Uploaded);

internal static class AttachmentUpload
{
    internal const long MaximumBytes = 256 * 1024 * 1024;
    internal static async Task<MessageFile?> Send(Connection machine, string session, FileItem item,
        Func<long, Task<bool>> allow, CancellationToken cancel)
    {
        await using var first = await item.OpenReadAsync(cancel).ConfigureAwait(false);
        long size = 0;
        if (first.CanSeek) size = first.Length;
        else
        {
            var block = new byte[512 * 1024];
            int read;
            while ((read = await first.ReadAsync(block, cancel).ConfigureAwait(false)) != 0)
            {
                size += read;
                if (size > MaximumBytes) break;
            }
        }
        if (!await allow(size).ConfigureAwait(false)) return null;
        await using var reopened = first.CanSeek ? null : await item.OpenReadAsync(cancel).ConfigureAwait(false);
        var stream = reopened ?? first;
        var begun = await machine.RequestAsync("query", "begin_upload", new JsonObject
            { ["session_id"] = session, ["name"] = item.Name, ["size"] = size }, cancel).ConfigureAwait(false);
        string path = (string?)begun?["content"] ?? throw new IOException("Missing upload path.");
        try
        {
            byte[] buffer = new byte[512 * 1024];
            long offset = 0;
            int read;
            while ((read = await stream.ReadAsync(buffer, cancel).ConfigureAwait(false)) > 0)
            {
                if (offset + read > size) throw new IOException("Attachment changed during the upload.");
                await machine.RequestAsync("query", "write_upload", new JsonObject { ["session_id"] = session,
                    ["path"] = path, ["offset"] = offset, ["bytes"] = Convert.ToBase64String(buffer, 0, read) }, cancel).ConfigureAwait(false);
                offset += read;
            }
            if (offset != size) throw new IOException("Attachment changed during the upload.");
            return new(item.Name, path, offset <= 10 * 1024 * 1024, true);
        }
        catch
        {
            await machine.RequestAsync("query", "discard_upload", new JsonObject
                { ["session_id"] = session, ["path"] = path }).ConfigureAwait(false);
            throw;
        }
    }

}
