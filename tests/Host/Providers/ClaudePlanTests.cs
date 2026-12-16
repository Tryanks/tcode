using System.Text.Json.Nodes;
using Tcode.Host.Import;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class ClaudePlanTests
{
    [TestMethod]
    public async Task TasksSurviveResumeAndTheNativeTranscriptImportsTheSamePlanChanges()
    {
        var events = new List<AgentEvent>();
        var rows = new List<JsonObject>();
        JsonArray[] Steps() => events.Where(e => e.Kind == AgentKind.PlanUpdated)
            .Select(e => e.Fields["steps"]!.AsArray()).ToArray();
        void Feed(ClaudeSession cli, JsonObject row)
        {
            row["parentUuid"] = rows.LastOrDefault()?["uuid"]?.ToString();
            row["uuid"] = Guid.NewGuid().ToString();
            cli.Event(row);
            var copy = row.DeepClone().AsObject();
            if (copy.Remove("tool_use_result", out var result)) copy["toolUseResult"] = result;
            rows.Add(copy);
        }
        void Tool(ClaudeSession cli, string name, string input, string output, bool failed = false)
        {
            var id = $"tool-{rows.Count}";
            Feed(cli, new()
            {
                ["type"] = "assistant",
                ["message"] = new JsonObject
                {
                    ["id"] = "msg-" + id, ["content"] = new JsonArray(new JsonObject
                        { ["type"] = "tool_use", ["id"] = id, ["name"] = name, ["input"] = JsonNode.Parse(input) })
                }
            });
            Feed(cli, new()
            {
                ["type"] = "user",
                ["message"] = new JsonObject
                {
                    ["content"] = new JsonArray(new JsonObject
                        { ["type"] = "tool_result", ["tool_use_id"] = id, ["content"] = "", ["is_error"] = failed })
                },
                ["tool_use_result"] = JsonNode.Parse(output)
            });
        }

        await using (var cli = new ClaudeSession(ProviderRecording.Bind("claude_code", events), ClaudeModels.Bundled))
        {
            Feed(cli, new()
            {
                ["type"] = "user", ["message"] = new JsonObject { ["content"] = "Plan the crossing" }
            });
            Tool(cli, "TaskCreate", """{"subject":"Check tide"}""", """{"task":{"id":"1","subject":"Check tide"}}""");
            Tool(cli, "TaskCreate", """{"subject":"Book"}""", """{"task":{"id":"2","subject":"Book"}}""");
            Tool(cli, "TaskUpdate", """{"taskId":"1","status":"completed"}""",
                """{"taskId":"1","success":true,"statusChange":{"from":"pending","to":"completed"}}""");
        }
        var first = Steps();
        Assert.AreEqual(3, first.Length);
        Assert.AreEqual("pending", (string?)first[0][0]?["status"]);
        Assert.AreEqual("completed", (string?)first[2][0]?["status"]);
        var binding = ProviderRecording.Bind("claude_code", events, "trip");
        var launch = binding.Launch with { Extras = new JsonObject { ["plan_steps"] = first[^1].DeepClone() } };
        await using (var cli = new ClaudeSession(binding with { Launch = launch }, ClaudeModels.Bundled))
        {
            Tool(cli, "TaskUpdate", """{"taskId":"2","status":"in_progress","subject":"Book ferry"}""",
                """{"taskId":"2","success":true,"updatedFields":["subject","status"],"statusChange":{"to":"in_progress"}}""");
            Tool(cli, "TaskUpdate", """{"taskId":"1","status":"deleted"}""",
                """{"taskId":"1","success":true,"updatedFields":["deleted"],"statusChange":{"to":"deleted"}}""");
            Tool(cli, "TaskList", "{}", """{"tasks":[]}""", failed: true);
            Tool(cli, "TaskGet", """{"taskId":"2"}""", """{"task":{"id":"2","subject":"Book ferry","status":"in_progress"}}""");
            Tool(cli, "TaskList", "{}", """{"tasks":[{"id":"2","subject":"Book ferry","status":"completed"}]}""");
        }
        var steps = Steps();
        Assert.AreEqual(6, steps.Length);
        Assert.AreEqual("Check tide", (string?)steps[3][0]?["step"]);
        Assert.AreEqual("Book ferry", (string?)steps[4].Single()?["step"]);
        Assert.AreEqual("inProgress", (string?)steps[4].Single()?["status"]);
        Assert.AreEqual("completed", (string?)steps[5].Single()?["status"]);
        var path = Path.GetTempFileName();
        try
        {
            File.WriteAllLines(path, rows.Select(row => row.ToJsonString()));
            var transcript = ClaudeHistory.Read(new(Path.GetTempPath(), "claude_code", path, "claude:tasks", null, 0, null), default);
            var imported = transcript.Entries.Where(e => e.Kind == AgentKind.PlanUpdated).Select(e => e.Data["steps"]).ToArray();
            Assert.AreEqual(steps.Length, imported.Length);
            for (int i = 0; i < steps.Length; i++) Assert.IsTrue(JsonNode.DeepEquals(steps[i], imported[i]));
        }
        finally { File.Delete(path); }
    }
}
