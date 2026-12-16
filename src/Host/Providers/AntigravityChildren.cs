using System.Text.Json;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class AntigravitySession
{
    private sealed class ChildTool(string id, string name, JsonObject input)
    {
        internal string Id => id;
        internal string Name => name;
        internal JsonObject Input => input;
        internal bool Settled { get; set; }
    }

    private sealed class Child(string item, string type, string description, string? parent, string cwd)
    {
        internal string ItemId => item;
        internal string Type => type;
        internal string Description => description;
        internal string? Parent => parent;
        internal string Directory { get; set; } = cwd;
        internal string? Id { get; set; }
        internal string? Model { get; set; }
        internal string? Answer { get; set; }
        internal string? Report { get; set; }
        internal string? Error { get; set; }
        internal bool Active { get; set; } = true;
        internal bool Yielded { get; set; }
        internal bool Killed { get; set; }
        internal bool Moved { get; set; }
        internal long LastStep { get; set; } = -1;
        internal long? LastFailure { get; set; }
        internal int Sequence { get; set; }
        internal TranscriptReader Tail { get; } = new();
        internal Queue<ChildTool> Pending { get; } = [];
        internal Dictionary<long, ChildTool> Background { get; } = [];
        internal Queue<string> Sent { get; } = [];
        internal JsonObject Snapshot(string status, string? summary = null) => new()
        {
            ["kind"] = "subagent", ["agent_type"] = type, ["description"] = description,
            ["model"] = Model, ["status"] = status, ["summary"] = summary
        };
    }

    private readonly HashSet<string> ignored = [];
    private readonly HashSet<string> sent = [];
    private readonly Dictionary<string, Child> spawns = [];
    private readonly Dictionary<string, Child> tracked = [];
    private bool HasChildren => spawns.Values.Any(child => child.Active);

    private bool Spawn(string id, JsonObject source, JsonObject input, string? parent)
    {
        if (!spawns.TryGetValue(id, out var child))
        {
            if (input.Trimmed("TypeName") is not { } type) return false;
            var prompt = input.Trimmed("Prompt");
            var description = input.Trimmed("Role") ?? prompt?.Split('\n')[0].Trim() ?? type;
            var cwd = parent is null ? Cwd : spawns.GetValueOrDefault(parent)?.Directory ?? Cwd;
            spawns[id] = child = new(id, type, description, parent, cwd)
            {
                Model = input.Trimmed("Model") is { } model && model != "inherit" ? model : null
            };
            FlushText();
            Item(id, child.Snapshot("in_progress"), parent: parent);
            if (prompt is not null) UserPrompt(child, id + ":prompt", prompt);
        }
        if (source.Text("status") is "failed" or "cancelled")
        {
            EndChild(child, source.Text("status") == "failed" ? "failed" : "interrupted", ToolError(source));
            return true;
        }
        if (source.Text("status") == "completed" &&
            (SpawnAck(source["rawOutput"]) ?? source.Rows("content")
                .Select(block => SpawnAck(block.Object("content")?["text"])).FirstOrDefault(ack => ack is not null)) is { } ack)
            Bind(child, ack);
        return true;
    }

    internal static JsonObject? SpawnAck(JsonNode? value)
    {
        var ack = value as JsonObject;
        if (value is JsonValue)
        {
            string text = value.ToString();
            int left = text.IndexOf('{'), right = text.LastIndexOf('}');
            if (left >= 0 && right > left) ack = ParseObject(text[left..(right + 1)]);
        }
        return AccountFiles.FileName(ack.Text("conversationId")) ? ack : null;
    }

    private void Bind(Child child, JsonObject row)
    {
        var id = row.Required("conversationId");
        if (!AccountFiles.FileName(id) || id == NativeId || child.Id is not null && id != child.Id ||
            tracked.TryGetValue(id, out var known) && known != child) return;
        child.Id = id;
        tracked[id] = child;
        Children[id] = child.ItemId;
        child.Tail.Path = AntigravityRecord.Transcript(StateDirectory, id);
        if (row.Text("state") == "SUBAGENT_STATE_KILLED") child.Killed = true;
        if (child.Moved) return;
        foreach (var workspace in row.Strings("workspaceUris"))
        {
            if (!Uri.TryCreate(workspace, UriKind.Absolute, out var path) || !path.IsFile || path.LocalPath == child.Directory) continue;
            Emit(AgentKind.SessionMoved, new JsonObject
            {
                ["from"] = child.Directory, ["to"] = path.LocalPath, ["parent_item_id"] = child.ItemId
            });
            child.Directory = path.LocalPath;
            child.Moved = true;
            break;
        }
    }

    private void ResumeChild(Child child)
    {
        if (child.Active || child.Killed) return;
        child.Active = true;
        child.Yielded = false;
        child.Answer = child.Report = child.Error = null;
        Item(child.ItemId, child.Snapshot("in_progress"), parent: child.Parent);
    }

    private void ChildMessage(string id, JsonObject data)
    {
        if (data.Text("Recipient") is not { } recipient || !tracked.TryGetValue(recipient, out var child) || !sent.Add(id)) return;
        ResumeChild(child);
        if (data.Trimmed("Message") is not { } text) return;
        child.Sent.Enqueue(text);
        UserPrompt(child, $"{child.ItemId}:followup-{++child.Sequence}", text);
    }

    private void UserPrompt(Child child, string id, string text)
        => Item(id, new JsonObject { ["kind"] = "user_message", ["text"] = text, ["attachments"] = new JsonArray() }, true, child.ItemId);

    private void EndChild(Child child, string status, string? detail = null)
    {
        if (!child.Active) return;
        child.Active = false;
        while (child.Pending.TryDequeue(out var tool)) ChildContent(child, tool, "interrupted");
        foreach (var entry in child.Background.Values) ChildContent(child, entry, "interrupted");
        child.Background.Clear();
        Item(child.ItemId, child.Snapshot(status, detail ?? child.Report ?? child.Answer), true, child.Parent);
    }

    private async Task PollChildrenAsync()
    {
        foreach (var owner in tracked.Keys.Prepend(NativeId).ToArray())
            foreach (var descriptor in await AntigravityRecord.DescriptorsAsync(StateDirectory, owner, Stopping))
            {
                var id = descriptor.Required("conversationId");
                if (ignored.Contains(id)) continue;
                if (!tracked.TryGetValue(id, out var child))
                {
                    var meta = descriptor.Object("subagentDescriptor");
                    var role = meta.Trimmed("role");
                    string? parent = owner == NativeId ? null : tracked.GetValueOrDefault(owner)?.ItemId;
                    child = spawns.Values.FirstOrDefault(spawn => spawn.Active && spawn.Id is null && spawn.Parent == parent &&
                        meta.Text("typeName") == spawn.Type && (role is null || role == spawn.Description));
                }
                if (child is not null) Bind(child, descriptor);
            }
        foreach (var (id, child) in tracked.Reverse().ToArray())
        {
            var before = child.Model;
            if (File.Exists(child.Tail.Path))
                foreach (var step in await child.Tail.ReadAsync(null, Stopping))
                    await StepAsync(child, step);
            var db = await AntigravityRecord.ReadAsync(StateDirectory, id, Stopping);
            var busy = db is { Generating: true } or { Running.Count: > 0 };
            if (busy) ResumeChild(child);
            if (!child.Active) continue;
            if (before != child.Model) Item(child.ItemId, child.Snapshot("in_progress"), parent: child.Parent);
            if (db?.Index is { } last && last >= child.LastStep)
                foreach (var (index, tool) in child.Background.ToArray())
                {
                    if (index > last || db.Running.Contains(index)) tool.Settled = false;
                    else if (!tool.Settled) tool.Settled = true;
                    else
                    {
                        child.Background.Remove(index);
                        ChildContent(child, tool, "completed");
                    }
                }
            if (child.Killed) { EndChild(child, "interrupted"); continue; }
            if (busy || child.Background.Count > 0 || spawns.Values.Any(other => other.Parent == child.ItemId && other.Active)) continue;
            if (child.Yielded) EndChild(child, "completed");
            else if (db?.Error == true && db.Index >= child.LastStep && db.Index != child.LastFailure &&
                child.Error?.StartsWith("A response attempt was discarded", StringComparison.Ordinal) != true &&
                child.Error?.StartsWith("A response attempt was blocked", StringComparison.Ordinal) != true)
            {
                child.LastFailure = db.Index;
                EndChild(child, "failed", child.Error);
            }
        }
    }

    private async Task StepAsync(Child child, JsonObject step)
    {
        if (step.Number("step_index") is not { } index) return;
        child.LastStep = Math.Max(index, child.LastStep);
        var id = $"{child.Id}:s{index}";
        var status = step.Text("status");
        var content = step.Text("content");
        switch (step.Text("type"))
        {
            case "PLANNER_RESPONSE":
                ResumeChild(child);
                child.Error = null;
                if (step.Trimmed("model") is { } model) child.Model = AntigravityRecord.Model(model);
                if (step.Text("thinking") is { Length: > 0 } thought) Item(id + ":thought", TextItem(thought, true), true, child.ItemId);
                var calls = step.Rows("tool_calls").ToList();
                for (int i = 0; i < calls.Count; i++)
                {
                    var entry = calls[i];
                    var input = Decode(entry.Object("args"));
                    string name = entry.Text("name") ?? "";
                    var lazy = LazyMcp(name, input);
                    var task = new ChildTool($"{id}:t{i}", lazy?.Name ?? McpName(name, knownServers) ?? name,
                        lazy?.Input as JsonObject ?? input);
                    child.Pending.Enqueue(task);
                    if (name == "invoke_subagent" && Spawn(task.Id, new(), input, child.ItemId)) continue;
                    if (name == "send_message" && input.Trimmed("Message") is { } report) child.Report = report;
                    ChildContent(child, task, "in_progress");
                }
                if (!string.IsNullOrWhiteSpace(content))
                {
                    child.Answer = content;
                    Item(id + ":msg", TextItem(content), true, child.ItemId);
                }
                child.Yielded = calls.Count == 0 && status == "DONE";
                if (child.Yielded)
                    while (child.Pending.TryDequeue(out var pending)) ChildContent(child, pending, "completed");
                break;
            case "GENERIC" when child.Pending.TryDequeue(out var tool):
                ResumeChild(child);
                var output = string.IsNullOrWhiteSpace(content) ? step.Text("error") : content;
                if (spawns.TryGetValue(tool.Id, out var nested))
                {
                    if (status != "ERROR" && SpawnAck(output) is { } ack) Bind(nested, ack);
                    else EndChild(nested, status == "ERROR" ? "failed" : "completed", output);
                    break;
                }
                var images = new JsonArray();
                foreach (var media in step.Rows("media"))
                    if (Uri.TryCreate(media.Text("uri"), UriKind.Absolute, out var file) && file.IsFile &&
                        await ProviderContent.ImageAsync(file.LocalPath, media.Text("mime_type"), Stopping) is { } image)
                        images.Add(image);
                ChildContent(child, tool, status switch { "ERROR" => "failed", "RUNNING" => "in_progress", _ => "completed" }, output, images);
                if (status == "RUNNING")
                {
                    Background(tool.Id, child.ItemId);
                    child.Background[index] = tool;
                }
                break;
            case "SYSTEM_MESSAGE" when index > 0 && content is not null:
                var message = SystemMessage(content);
                if (message is null) break;
                ResumeChild(child);
                child.Yielded = false;
                var (sender, body) = message.Value;
                var prefix = child.Id + "/task-";
                if (sender.StartsWith(prefix, StringComparison.Ordinal) && long.TryParse(sender[prefix.Length..], out var taskIndex))
                {
                    if (body.Split("finished with result:", 2) is [_, var reply] && child.Background.Remove(taskIndex, out var completed))
                        ChildContent(child, completed, "completed", reply.Trim());
                }
                else if (child.Sent.TryPeek(out var sentText) && sentText.Trim() == body.Trim()) child.Sent.Dequeue();
                else if (body.Trim().Length > 0) UserPrompt(child, id + ":msg-in", body);
                break;
            case "ERROR_MESSAGE": child.Error = step.Trimmed("error") ?? content; break;
        }
    }

    private void ChildContent(Child child, ChildTool tool, string status, string? result = null, JsonArray? images = null)
    {
        var input = tool.Input;
        JsonObject item;
        if (tool.Name == "run_command")
        {
            long? code = null;
            if (result?.Split("Command exited with code ", 2) is [_, var rest] &&
                long.TryParse(new string(rest.TakeWhile(c => c == '-' || char.IsAsciiDigit(c)).ToArray()), out var parsed)) code = parsed;
            item = CommandItem(input.Text("CommandLine") ?? tool.Name, result ?? "", status, code);
        }
        else
        {
            item = ToolItem(tool.Name, input, result, status);
            if (tool.Name == "read_file" && input.Text("Path") is { } path)
                item["family"] = new JsonObject { ["type"] = "read", ["path"] = path, ["first_line"] = input.Number("StartLine") };
            if (images is { Count: > 0 }) item["image_reads"] = images;
        }
        Item(tool.Id, item, status != "in_progress", child.ItemId);
    }

    internal static (string Sender, string Content)? SystemMessage(string raw)
    {
        const string open = "<SYSTEM_MESSAGE>", close = "</SYSTEM_MESSAGE>";
        if (raw.IndexOf(open, StringComparison.Ordinal) is var start && start >= 0) raw = raw[(start + open.Length)..];
        if (raw.LastIndexOf(close, StringComparison.Ordinal) is var end && end >= 0) raw = raw[..end];
        if (!raw.TrimStart().StartsWith("[Message]", StringComparison.Ordinal) || raw.Split("sender=", 2) is not [_, var value] ||
            value.Split("content=", 2) is not [var sender, var content]) return null;
        return (sender.Trim().Split((char[]?)null, 2)[0], content.TrimEnd());
    }

    internal static JsonObject Decode(JsonObject? fields)
    {
        var result = fields?.Copy() ?? new();
        foreach (var (key, value) in fields ?? new JsonObject())
        {
            if (value is not JsonValue raw || !raw.TryGetValue<string>(out var text)) continue;
            try { result[key] = JsonNode.Parse(text); }
            catch (JsonException)
            {
                if (!text.StartsWith('"') || text.Split("\n<truncated ", 2) is not [var body, var suffix]) continue;
                for (int keep = body.Length; keep >= Math.Max(1, body.Length - 6); keep--)
                    try
                    {
                        result[key] = JsonNode.Parse(body[..keep] + "\"")?.ToString() + "\n<truncated " + suffix;
                        break;
                    }
                    catch (JsonException) { }
            }
        }
        return result;
    }
}
