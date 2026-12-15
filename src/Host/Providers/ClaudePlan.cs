using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed class ClaudePlan
{
    private sealed record Entry(string Id, string Subject, string Status);
    private readonly List<Entry> tasks = [];

    internal ClaudePlan(JsonArray? saved = null)
    {
        if (saved == null) return;
        foreach (var row in saved)
            if (row.Text("task_id") is { } id && row.Trimmed("step") is { } subject)
                tasks.Add(new(id, subject, ProviderContent.StepStatus(row.Text("status"))));
    }

    internal JsonArray? Apply(JsonObject tool, JsonObject? result)
    {
        if (result == null || !result.Flag("success", true)) return null;
        switch (tool.Text("name"))
        {
            case "TaskList" when result["tasks"] is JsonArray:
                var next = new List<Entry>();
                foreach (var row in result.Rows("tasks"))
                {
                    if (row.Text("id") is not { } id || row.Trimmed("subject") is not { } subject) return null;
                    if (row.Text("status") != "deleted") next.Add(new(id, subject, ProviderContent.StepStatus(row.Text("status"))));
                }
                if (next.SequenceEqual(tasks)) return null;
                tasks.Clear();
                tasks.AddRange(next);
                break;
            case "TaskGet" or "TaskCreate" when result.Object("task") is { } task:
                if (task.Text("id") is not { } created ||
                    !Update(created, task.Trimmed("subject"), task.Text("status"))) return null;
                break;
            case "TaskUpdate" when result.Text("taskId") is { } updated:
                var input = tool.Object("input");
                if (input.Text("taskId") != updated) return null;
                var changed = result.Strings("updatedFields").ToHashSet();
                string? title = changed.Contains("subject") ? input.Trimmed("subject") : null;
                string? status = result.Object("statusChange").Text("to") ??
                    (changed.Contains("status") ? input.Text("status") : null);
                if (!Update(updated, title, status)) return null;
                break;
            default:
                return null;
        }
        return tasks.Select(t => new JsonObject
        {
            ["step"] = t.Subject, ["status"] = t.Status, ["task_id"] = t.Id
        }).Copies();
    }

    private bool Update(string id, string? title, string? status)
    {
        int index = tasks.FindIndex(task => task.Id == id);
        if (status == "deleted")
        {
            if (index < 0) return false;
            tasks.RemoveAt(index);
        }
        else if (index < 0)
        {
            if (title == null) return false;
            tasks.Add(new(id, title, ProviderContent.StepStatus(status)));
        }
        else
        {
            var before = tasks[index];
            var after = new Entry(id, title ?? before.Subject, ProviderContent.StepStatus(status ?? before.Status));
            if (before == after) return false;
            tasks[index] = after;
        }
        return true;
    }
}
