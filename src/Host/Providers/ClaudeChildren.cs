using System.Text.Json.Nodes;

namespace Tcode.Host.Providers;

internal sealed partial class ClaudeSession
{
    private readonly Dictionary<string, int> childPrompts = [];
    private readonly HashSet<string> completedChildren = [];
    private readonly HashSet<string> deferredMoves = [];
    private readonly Dictionary<string, string> preferredTranscripts = [];

    protected override bool OutlivesTurn(string id, JsonObject entry)
        => draining.ContainsKey(id) || tails.ContainsKey(id) || activeTools.ContainsKey(id) && taskTools.ContainsValue(id);

    private void ChildRecord(string parent, JsonObject data)
    {
        if (data.ContainsKey("attachment") || data.Flag("isMeta") || data.Flag("isSynthetic") ||
            data.Object("message") is not { } message) return;
        if (data.Text("uuid") is { } key && !childRecords.Add(parent + ":" + key)) return;
        if (data.Text("type") == "user")
        {
            if (message.Text("content") is { } raw) ChildText(parent, raw);
            foreach (var block in message.Rows("content"))
            {
                if (block.Text("type") == "text" && block.Text("text") is { } text) ChildText(parent, text);
                if (block.Text("type") != "tool_result" || block.Text("tool_use_id") is not { } call) continue;
                string id = $"{parent}:{call}";
                if (!activeTools.ContainsKey(id))
                {
                    if (parents.GetValueOrDefault(call) != parent) continue;
                    id = call;
                }
                var result = block.Copy();
                result["tool_use_id"] = id;
                EndTool(result, data.Object("tool_use_result") ?? data.Object("toolUseResult"), parent);
            }
            return;
        }
        if (data.Text("type") != "assistant") return;
        var child = activeTools.GetValueOrDefault(parent) ?? draining.GetValueOrDefault(parent);
        if (child is not null && child.Text("kind") == "subagent")
        {
            var model = message.Trimmed("model") ?? child.Text("model");
            var effort = data.Trimmed("effort") ?? child.Text("effort");
            if (model != child.Text("model") || effort != child.Text("effort"))
            {
                child["model"] = model;
                child["effort"] = effort;
                if (!draining.ContainsKey(parent)) Item(parent, child, parent: parents.GetValueOrDefault(parent));
            }
        }
        string source = message.Text("id") ?? data.Text("uuid") ?? "assistant";
        int at = 0;
        foreach (var block in message.Rows("content"))
        {
            var id = $"{parent}:{source}:{at++}";
            if (block.Text("type") is "text" or "thinking")
            {
                var text = block.Text("thinking") ?? block.Text("text");
                if (!string.IsNullOrEmpty(text) && completedChildren.Add(id))
                    Item(id, TextItem(text, block.Text("type") == "thinking"), true, parent);
            }
            else if (block.Text("type") == "tool_use" && block.Text("id") is { } raw && raw != parent)
            {
                var call = block.Copy();
                var nested = block.Text("name") is "Agent" or "Task";
                var tool = nested ? raw : $"{parent}:{raw}";
                if (activeTools.ContainsKey(tool) || completedChildren.Contains(tool)) continue;
                call["id"] = tool;
                StartTool(call, parent);
            }
        }
    }

    private void ChildText(string parent, string text)
    {
        var value = text.TrimStart();
        if (value.Length == 0 || value.StartsWith("<command-message>") || value.StartsWith("<command-name>") ||
            value.StartsWith("<local-command-stdout>") || value.StartsWith("Caveat: The messages below") ||
            value.StartsWith("[Request interrupted by user")) return;
        int index = childPrompts[parent] = childPrompts.GetValueOrDefault(parent) + 1;
        Item($"{parent}:user-{index}", new JsonObject
        {
            ["kind"] = "user_message", ["text"] = text, ["attachments"] = new JsonArray()
        }, true, parent);
    }

    internal static string? Handback(JsonObject? fields, string? fallback)
    {
        if (fields?.ContainsKey("handback") == true)
        {
            var report = fields.Object("handbackReport") ?? fields.Object("handback_report");
            if (report.Text("text") is not { } text || string.IsNullOrWhiteSpace(text)) return null;
            return report.Text("warning") is { } warning ? $"{warning}\n\n{text}" : text;
        }
        var visible = fallback?.TrimStart();
        return string.IsNullOrEmpty(visible) || visible.StartsWith("This agent's report was delivered to you") ||
            visible.StartsWith("This agent has not reported yet") ||
            visible.StartsWith("The subagent ended without delivering a report") ? null : fallback;
    }

    private async Task MoveTaskAsync(string id, CancellationToken cancel)
    {
        bool announced = taskTools.ContainsValue(id);
        try
        {
            var result = await ControlAsync("background_tasks", new JsonObject { ["tool_use_id"] = id }, cancel);
            if (result.Flag("backgrounded", true))
            {
                if (activeTools.ContainsKey(id)) Background(id, parents.GetValueOrDefault(id));
                return;
            }
        }
        catch (RpcFailure) when (!announced && activeTools.ContainsKey(id)) { }
        if (!activeTools.ContainsKey(id)) return;
        if (announced) Warn("Claude could not move this task to the background.");
        else if (taskTools.ContainsValue(id)) await MoveTaskAsync(id, cancel);
        else deferredMoves.Add(id);
    }

    private async Task TailChildAsync(string session, string task, string id)
    {
        if (!AccountFiles.FileName(task)) return;
        var reader = new TranscriptReader();
        while (!Stopping.IsCancellationRequested)
        {
            bool last = draining.ContainsKey(id);
            if (reader.Path is null || !File.Exists(reader.Path))
            {
                var preferred = preferredTranscripts.GetValueOrDefault(id);
                reader.Path = await Task.Run(() =>
                {
                    if (preferred is not null && File.Exists(preferred)) return preferred;
                    if (Transcript(session) is not { } file) return null;
                    var root = Path.Combine(Path.GetDirectoryName(file)!, session, "subagents");
                    if (!Directory.Exists(root)) return null;
                    return Directory.EnumerateFiles(root, "agent-*.jsonl", new EnumerationOptions
                    {
                        RecurseSubdirectories = true, MaxRecursionDepth = 6, AttributesToSkip = FileAttributes.ReparsePoint
                    }).FirstOrDefault(path => Path.GetFileName(path) == $"agent-{task}.jsonl");
                }, Stopping);
            }
            if (reader.Path is not null && File.Exists(reader.Path))
                foreach (var entry in await reader.ReadAsync(null, Stopping)) ChildRecord(id, entry);
            if (last) return;
            await Task.Delay(220, Stopping);
        }
    }
}
