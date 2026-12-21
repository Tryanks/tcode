using System.Text;
using System.Text.Json.Nodes;
using Tcode.Host.Import;
using ZstdSharp;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class HistoryImportTests
{
    private static string Sample(string name) => Path.Combine(AppContext.BaseDirectory, "Import", name + ".jsonl");
    private static Transcript.Entry[] Items(Transcript thread) =>
        thread.Entries.Where(e => e.Kind == AgentKind.ItemCompleted).ToArray();

    private static Transcript Codex(string file)
    {
        var history = new ExternalHistory([], null, default);
        return CodexHistory.Read(new("/work/example", "codex_cli", Sample(file), "codex:example", null, 0, null), history, default);
    }

    [TestMethod]
    public void CodexRolloutKeepsTerminalInputPlanImageAndToolDiscovery()
    {
        var thread = Codex("codex_rollout");
        var entries = Items(thread);
        Assert.AreEqual(15, entries.Length);
        var plan = thread.Entries.Single(e => e.Kind == AgentKind.PlanUpdated);
        Assert.AreEqual("Lint", (string?)plan.Data["steps"]?[1]?["step"]);
        Assert.AreEqual("List the files", (string?)entries[0].Content["text"]);
        Assert.AreEqual("Listing first.", (string?)entries[1].Content["text"]);
        Assert.AreEqual("ls -la", (string?)entries[2].Content["command"]);
        Assert.AreEqual("Example readme\n", (string?)entries[3].Content["output"]);
        Assert.AreEqual("image/png", (string?)entries[4].Content["image"]?["media_type"]);
        Assert.AreEqual("clicked OK", (string?)entries[5].Content["output"]);
        Assert.AreEqual("calendar/list_events", (string?)entries[6].Content["family"]?["tools"]?[0]);
        var repl = entries[7].Content;
        Assert.AreEqual("print(1)", (string?)repl["input"]?[0]);
        Assert.AreEqual("exit()", (string?)repl["input"]?[1]);
        Assert.AreEqual(">>> 1\n>>> ", (string?)repl["output"]);
        Assert.AreEqual(0, (int?)repl["exit_code"]);
        Assert.AreEqual("failed", (string?)entries[8].Content["status"]);
        Assert.AreEqual("interrupted", (string?)entries[9].Content["status"]);
        Assert.AreEqual("modify", (string?)entries[10].Content["changes"]?[0]?["kind"]);
        Assert.AreEqual("interrupted", (string?)entries[11].Content["status"]);
        Assert.AreEqual("interrupted", (string?)entries[12].Content["status"]);
        Assert.AreEqual("Done.", (string?)entries[13].Content["text"]);
        Assert.AreEqual("Keep the build", (string?)entries[14].Content["text"]);
    }

    [TestMethod]
    public void PaginatedRolloutReconcilesResultMessagesAndItemCompletions()
    {
        var entries = Items(Codex("codex_paginated_rollout"));
        Assert.AreEqual(5, entries.Length);
        Assert.AreEqual("make test", (string?)entries[1].Content["command"]);
        Assert.AreEqual("1 failed\n", (string?)entries[1].Content["output"]);
        Assert.AreEqual("failed", (string?)entries[1].Content["status"]);
        Assert.AreEqual("exec", (string?)entries[2].Content["name"]);
        Assert.AreEqual("git status --short", (string?)entries[3].Content["command"]);
        Assert.AreEqual(" M README.md\n", (string?)entries[3].Content["output"]);
        Assert.AreEqual("@@ -1 +1 @@\n-Example readme\n+Example readme, revised\n", (string?)entries[4].Content["changes"]?[0]?["diff"]);
    }

    [TestMethod]
    public void ClaudeReplaysTheRecordedBranchWithExitCodesAndCommands()
    {
        var info = new ExternalThread("/work/example", "claude_code", Sample("claude_transcript"), "claude:example", null, 0, null);
        var thread = ClaudeHistory.Read(info, default);
        var items = Items(thread);
        Assert.AreEqual("Readme review", thread.Title);
        Assert.AreEqual(11, items.Length);
        Assert.AreEqual("Read the readme", (string?)items[0].Content["text"]);
        Assert.AreEqual("Reading it.", (string?)items[1].Content["text"]);
        Assert.AreEqual("Read", (string?)items[2].Content["name"]);
        Assert.AreEqual("1", items[2].Content["family"]?["first_line"]?.ToString());
        Assert.AreEqual("2", items[3].Content["exit_code"]?.ToString());
        Assert.AreEqual("make: *** No targets.  Stop.", (string?)items[3].Content["output"]);
        Assert.AreEqual("@@ -1,1 +1,1 @@\n-Example readme\n+Example readme, revised", (string?)items[4].Content["changes"]?[0]?["diff"]);
        Assert.AreEqual("plan", (string?)items[5].Content["kind"]);
        Assert.AreEqual("Done.", (string?)items[6].Content["text"]);
        Assert.AreEqual("/review src", (string?)items[7].Content["text"]);
        Assert.AreEqual("/cost", (string?)items[8].Content["text"]);
        Assert.AreEqual("Total cost: $0.00", (string?)items[9].Content["summary"]);
        Assert.AreEqual("interrupted", (string?)items[10].Content["status"]);
        Assert.AreEqual(1, thread.Entries.Count(e => e.Kind == AgentKind.ContextCompacted));
    }

    [TestMethod]
    public async Task ScanAndImportSixSourcesRestoresOriginalCursorsAndRejectsForeignFiles()
    {
        using var profile = new TemporaryProfile();
        var cwd = Directory.CreateDirectory(Path.Combine(profile.Root, "workspace")).FullName;
        var desktop = Directory.CreateDirectory(Path.Combine(profile.Root, "desktop")).FullName;
        var claude = Directory.CreateDirectory(Path.Combine(profile.Root, "projects", "slug")).FullName;
        var codex = Directory.CreateDirectory(Path.Combine(profile.Root, "archived_sessions", "day")).FullName;
        var folder = JsonValue.Create(cwd)!.ToJsonString();
        foreach (var entry in new[] { "cli", "sdk-ts", "t3-code", "desktop" })
        {
            string text = File.ReadAllText(Sample("claude_transcript")).Replace("\"/work/example\"", folder)
                .Replace("\"entrypoint\":\"cli\"", $"\"entrypoint\":\"{entry}\"");
            var session = JsonNode.Parse(text.Split('\n')[0])!["sessionId"]!.GetValue<string>();
            File.WriteAllText(Path.Combine(claude, entry + ".jsonl"), text.Replace(session, entry));
        }
        File.WriteAllText(Path.Combine(desktop, "local_title.json"), """{"cliSessionId":"desktop","title":"Retained desktop title"}""");
        foreach (var file in new[] { "codex_rollout", "codex_paginated_rollout" })
        {
            string text = File.ReadAllText(Sample(file)).Replace("\"/work/example\"", folder);
            string path = Path.Combine(codex, "rollout-2026-01-02T03-00-00-" + file + ".jsonl");
            if (file == "codex_rollout")
            {
                using var output = File.Create(path + ".zst");
                using var compressed = new CompressionStream(output);
                compressed.Write(Encoding.UTF8.GetBytes(text));
            }
            else
            {
                var lines = text.Split('\n');
                var meta = JsonNode.Parse(lines[0])!;
                meta["payload"]!["originator"] = "Codex Desktop";
                lines[0] = meta.ToJsonString();
                File.WriteAllLines(path, lines);
            }
        }
        var roots = new[] { new HistoryRoot("claude_code", "account", profile.Root), new HistoryRoot("codex", "work", profile.Root) };
        await using (var host = new HostRuntime(profile.Root))
        {
            await ProfileStore.OpenAsync(host);
            host.Register(new SessionModule()).Register(new ExternalImportModule(roots, desktop));
            await host.StartAsync();
            var history = await host.InvokeAsync(HostPeer.Local, "query", "scan_external_history", new());
            var threads = history["content"]!["dirs"]![0]!["threads"]!.AsArray();
            CollectionAssert.AreEquivalent(new[] { "claude_code", "claude_agent_sdk", "t3_code", "claude_desktop", "codex_cli", "codex_desktop" },
                threads.Select(t => (string)t!["source"]!).ToArray(), history.ToJsonString());
            var otherFile = threads[0]!.DeepClone();
            otherFile["file"] = Path.Combine(profile.Root, "settings.json");
            threads.Insert(0, otherFile);
            threads.Add(threads[1]!.DeepClone());
            var request = new JsonObject { ["project_id"] = "p", ["threads"] = threads.DeepClone() };
            var finished = new TaskCompletionSource<JsonNode>(TaskCreationOptions.RunContinuationsAsynchronously);
            using var subscription = await host.OnHostAsync(() =>
            {
                host.Projects.Add("p", new() { ["id"] = "p", ["name"] = "Imported", ["root"] = cwd });
                return host.Subscribe(new HostCall(HostPeer.Local, "external_import", request), packet =>
                {
                    var state = packet["content"]?["status"]?["state"];
                    if ((string?)state?["type"] == "finished") finished.TrySetResult(state["content"]!);
                });
            });
            var response = await host.InvokeAsync(HostPeer.Local, "command", "start_external_import", request);
            Assert.IsTrue((bool)response["content"]!);
            var summary = await finished.Task.WaitAsync(TimeSpan.FromSeconds(20));
            Assert.AreEqual(6, (int?)summary["imported"], summary.ToJsonString());
            Assert.AreEqual(1, (int?)summary["skipped"]);
            Assert.AreEqual(1, summary["failed"]!.AsArray().Count);
            await host.OnHostAsync(subscription.Dispose);
        }
        await using var reopened = await ApplicationHost.OpenAsync(profile.Root);
        Assert.AreEqual(6, reopened.Sessions.Count);
        Assert.AreEqual(4, reopened.Sessions.Values.Count(s => s.Meta["resume_cursor"]?["session_id"] != null));
        Assert.AreEqual(2, reopened.Sessions.Values.Count(s => s.Meta["resume_cursor"]?["thread_id"] != null));
        Assert.AreEqual("Retained desktop title", reopened.Sessions.Values.Single(s => (string?)s.Meta["imported_from"] == "claude:desktop").Meta.Required("title"));
        Assert.IsTrue(reopened.Sessions.Values.All(s => s.Meta["profile_id"] != null && s.Records.Count > 1));
    }
}
