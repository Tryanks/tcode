using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.Tests.SessionFixture;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class SessionSelectionTests
{
    static string? Selection(JsonObject status, string name) => (string?)status["provider_option_selections"]!
        .AsArray().SingleOrDefault(item => (string?)item?["id"] == name)?["value"];

    [TestMethod]
    public async Task ChangingAnotherAcpAgentBeforeRelayCannotReconfigureTheRunningAgent()
    {
        await using var f = new SessionFixture();
        f.Host.Register(new ProviderModule());
        await f.Host.StartAsync();
        foreach (string route in new[] { "east", "west" })
        {
            await f.Command("add_custom_acp_agent", new JsonObject
            {
                ["name"] = route, ["args"] = new JsonArray("--acp-route", route),
                ["command"] = Path.Combine(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : ""))
            });
        }
        Task Select(string session, string route) => f.Command("set_active_acp_agent", new JsonObject
        {
            ["session_id"] = session, ["id"] = "custom:" + route
        });
        async Task<string> Send(string route)
        {
            var id = await f.Draft();
            await Select(id, route);
            await f.Command("send_turn", id, """{"text":"Schedule","attachment_paths":[]}""");
            await f.WaitUntil(() => f.Host.Sessions[id].Records.Any(row => row["event"]?["type"]?.ToString() == "turn_completed"));
            var status = await f.Topic("session_status", id);
            Assert.AreEqual(route, (string?)status["provider_commands"]?[0]?["name"]);
            return id;
        }
        await Send("east");
        string source = await Send("west");
        await f.Command("set_active_option", source, """{"id":"acp:mode","value":"plan"}""");
        await f.WaitUntil(() => Selection(f.Host.Sessions[source].Status, "acp:mode") == "plan");
        await Select(source, "east");
        await f.Command("set_active_option", source, """{"id":"acp:mode","value":"code"}""");
        await f.Host.OnHostAsync(() =>
        {
            var session = f.Host.Sessions[source];
            f.Sessions.Receive(session, new(AgentKind.ProviderCommands, Data("""{"commands":[{"name":"late-west"}]}""")));
            f.Sessions.Receive(session, new(AgentKind.ProviderOptions, Data("""
                {"descriptors":[{"id":"acp:mode","kind":"select","label":"Mode","default_value":"ask"}],
                 "selections":[{"id":"acp:mode","value":"ask"}]}
                """)));
        });
        var pending = await f.Topic("session_status", source);
        var sent = File.ReadAllLines(Path.Combine(f.Project, "west.modes"));
        CollectionAssert.AreEqual(new[] { "plan" }, sent);
        Assert.AreEqual("east", (string?)pending["provider_commands"]?[0]?["name"]);
        Assert.AreEqual("code", Selection(pending, "acp:mode"));
        await Select(source, "west");
        var restored = await f.Topic("session_status", source);
        Assert.IsNull(restored["relay_confirmation"]);
        Assert.AreEqual("west-model", (string?)restored["running_model"]);
        Assert.AreEqual("plan", Selection(restored, "acp:mode"));
        Assert.AreEqual("west", (string?)restored["provider_commands"]?[0]?["name"]);
        await f.Host.OnHostAsync(() => f.Sessions.StopAsync(f.Host.Sessions[source], default));
        await f.Command("send_turn", source, """{"text":"Return","attachment_paths":[]}""");
        await f.WaitUntil(() => f.Host.Sessions[source].Records.Count(row => row["event"]?["type"]?.ToString() == "turn_completed") == 2);
        var reopened = await f.Topic("session_status", source);
        Assert.AreEqual("west-model", (string?)reopened["running_model"]);
        Assert.AreEqual("plan", Selection(reopened, "acp:mode"));
        Assert.AreEqual("west", (string?)reopened["provider_commands"]?[0]?["name"]);
    }

    [TestMethod]
    public async Task AcpCatalogPopulatesEmptyDraftsWithoutReplacingTheSavedModel()
    {
        await using var f = new SessionFixture();
        var past = f.Add("past", "acp");
        past.Meta["acp_agent_id"] = "local";
        past.Meta["option_selections"] = JsonNode.Parse("""[{"id":"acp:model","value":"retained"},{"id":"acp:mode","value":"ask"}]""");
        var fresh = f.Add("draft", "acp");
        fresh.Meta["draft_text"] = "draft";
        fresh.Meta["acp_agent_id"] = "local";
        f.Host.Settings["acp_agents"] = Data("""
            {"local":{"id":"local","name":"Local","launch":{"kind":"custom","command":"absent-local-command"}}}
            """);
        await File.WriteAllTextAsync(Path.Combine(f.Host.DataDirectory, "acp-catalog-6c6f63616c.json"), """
            {"models":[{"id":"other","is_default":false},{"id":"regular","is_default":true}],
             "options":[{"id":"acp:mode","kind":"select","label":"Mode","default_value":"ask","options":[]}]}
            """);
        await File.WriteAllTextAsync(Path.Combine(f.Host.DataDirectory, "commands-acp-6c6f63616c.json"), """
            [{"name":"local-command","description":"A stored command","kind":"command"}]
            """);
        f.Host.Register(new ProviderModule());
        await f.Host.StartAsync();
        await f.WaitUntil(() => (string?)fresh.Meta["model"] == "regular");
        Assert.AreEqual("retained", (string?)past.Meta["model"]);
        Assert.AreEqual("acp:mode", (string?)past.Meta["option_selections"]!.AsArray().Single()?["id"]);
        var status = await f.Topic("session_status", fresh.Id);
        Assert.AreEqual("regular", (string?)status["requested_model"]);
        Assert.AreEqual("acp:mode", (string?)status["provider_option_descriptors"]?[0]?["id"]);
        Assert.AreEqual("local-command", (string?)status["provider_commands"]?[0]?["name"]);
        await f.Command("set_active_acp_agent", fresh.Id, """{"id":"local","model":"other"}""");
        await f.Host.OnHostAsync(() => f.Sessions.Refresh(fresh));
        Assert.AreEqual("other", (string?)fresh.Meta["model"]);
    }

    [TestMethod]
    public async Task DraftInheritsLocalEffortAndHonoursProjectPermissionWhileModelChangesRememberEffort()
    {
        await using var f = new SessionFixture();
        var local = f.Add("local");
        local.Meta["model"] = "small";
        local.Meta["updated_at"] = 600;
        local.Meta["option_selections"] = JsonNode.Parse("""[{"id":"reasoningEffort","value":"low"},{"id":"permissions","value":"ask"}]""");
        var elsewhere = f.Add("elsewhere");
        elsewhere.Meta["project_id"] = "other";
        elsewhere.Meta["model"] = "small";
        elsewhere.Meta["updated_at"] = 700;
        elsewhere.Meta["option_selections"] = JsonNode.Parse("""[{"id":"reasoningEffort","value":"medium"}]""");
        var larger = f.Add("larger");
        larger.Meta["model"] = "large";
        larger.Meta["updated_at"] = 500;
        larger.Meta["option_selections"] = JsonNode.Parse("""[{"id":"reasoningEffort","value":"high"}]""");
        f.Host.Projects[f.ProjectId]["permission_defaults"] = Data("""{"codex":"read_only"}""");
        await f.Host.StartAsync();
        var draft = await f.Draft();
        var status = await f.Topic("session_status", draft);
        Assert.AreEqual("small", (string?)status["running_model"]);
        Assert.AreEqual("low", Selection(status, "reasoningEffort"));
        Assert.AreEqual("read_only", Selection(status, "permissions"));
        await f.Command("set_active_option", draft, """{"id":"permissions","value":"ask"}""");
        await f.Command("set_active_model", draft, """{"provider":"codex","model":"large"}""");
        var next = await f.Topic("session_status", draft);
        Assert.AreEqual("large", (string?)next["running_model"]);
        Assert.AreEqual("high", Selection(next, "reasoningEffort"));
        Assert.AreEqual("ask", Selection(next, "permissions"));
        await f.Command("set_active_option", draft, """{"id":"permissions","value":null}""");
        Assert.AreEqual("ask", Selection(await f.Topic("session_status", draft), "permissions"));
    }

    [TestMethod]
    public async Task UpdatingAnAccountHidesDisabledDefaultsEvenForAnExistingDraft()
    {
        await using var f = new SessionFixture();
        var past = f.Add("past");
        past.Meta["model"] = "previous-choice";
        past.Meta["profile_id"] = "primary";
        f.Host.Settings["profiles"] = Data("""{"primary":{"kind":"codex","enabled":true}}""");
        await f.Host.StartAsync();
        string draft = await f.Draft();
        Assert.AreEqual("primary", (string?)(await f.Topic("session_status", draft))["requested_profile_id"]);
        await f.Host.OnHostAsync(() =>
        {
            f.Host.Settings["profiles"]!["primary"]!["enabled"] = false;
            f.Host.Settings["providers"] = Data("""{"codex":{"enabled":false}}""");
            f.Host.NotifySettingsChanged();
        });
        Assert.AreEqual(draft, await f.Draft());
        var status = await f.Topic("session_status", draft);
        Assert.AreEqual("claude_code", (string?)status["provider"]);
        Assert.IsNull(status["requested_profile_id"]);
        Assert.IsNull(Selection(status, "permissions"));
        Assert.AreEqual("auto", Selection(status, "permissionMode"));
    }

    [TestMethod]
    public async Task WireOptionsRetireMissingDescriptorsWhileCatalogUpdatesAreIncremental()
    {
        await using var f = new SessionFixture();
        var wire = f.Add("wire", "acp");
        var catalog = f.Add("catalog");
        await f.Host.StartAsync();
        await f.Host.OnHostAsync(() =>
        {
            foreach (var session in new[] { wire, catalog })
            {
                f.Sessions.Receive(session, new(AgentKind.ProviderOptions, Data("""
                    {"descriptors":[{"kind":"boolean","id":"fast","label":"Fast","default_value":false}],
                     "selections":[{"id":"fast","value":true}]}
                    """)));
                f.Sessions.Receive(session, new(AgentKind.ProviderOptions, Data("""
                    {"descriptors":[{"kind":"select","id":"contextWindow","label":"Window","role":"context_window","options":[],"default_value":"200k"}],
                     "selections":[{"id":"contextWindow","value":"1M"}]}
                    """)));
                f.Sessions.Receive(session, new(AgentKind.TokenUsage, Data("""{"context_window":1500000}""")));
            }
        });
        var current = await f.Topic("session_status", wire.Id);
        Assert.AreEqual(1, current["provider_option_descriptors"]!.AsArray().Count);
        Assert.AreEqual(1, current["provider_option_requested_selections"]!.AsArray().Count);
        Assert.AreEqual("1M", Selection(current, "contextWindow"));
        Assert.AreEqual(1000000L, (long?)current["context_window"]);
        var options = await f.Topic("session_status", catalog.Id);
        Assert.AreEqual(3, options["provider_option_descriptors"]!.AsArray().Count);
        Assert.AreEqual(200000L, (long?)options["context_window"]);
    }

    [TestMethod]
    public async Task ColdRepairClosesAnAbandonedNativeRunAtTheLastKnownTimestamp()
    {
        await using var f = new SessionFixture();
        var interrupted = f.Add("broken");
        interrupted.Meta["updated_at"] = 100L;
        interrupted.Records.Add(Data("""{"ts":95000,"event":{"type":"turn_started","turn_id":"previous"}}"""));
        interrupted.Records.Add(Data("""{"ts":100000,"event":{"type":"session_closed","reason":"Stopped"}}"""));
        f.Host.Settings["settlement_automation"] = "off";
        await f.Host.StartAsync();
        var repaired = interrupted.Records.Last();
        Assert.AreEqual(100000L, (long?)repaired["ts"]);
        Assert.AreEqual(100L, (long?)interrupted.Meta["updated_at"]);
        Assert.AreEqual("turn_completed", (string?)repaired["event"]?["type"]);
        Assert.AreEqual("interrupted", (string?)repaired["event"]?["status"]);
        Assert.AreEqual(5000L, f.Sessions.Timeline(interrupted).Current?.Elapsed);
        await f.Host.OnHostAsync(() => f.Sessions.Restore(interrupted));
        Assert.AreEqual(3, interrupted.Records.Count);
    }

    [TestMethod]
    public async Task AnInvalidWorktreeBaseHoldsScheduledMessagesUntilCheckoutIsRepaired()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        var host = repo.Host;
        host.Sessions.Clear();
        host.Settings["providers"] = new JsonObject
        {
            ["claude"] = new JsonObject { ["binary_path"] = Path.Combine(repo.Home.FullName, "missing") }
        };
        host.Register(new ProviderModule()).Register(new SessionModule(Path.Combine(repo.Home.FullName, "scratch")));
        await host.StartAsync();
        Task<JsonObject> Run(string type, JsonObject args) => host.InvokeAsync(HostPeer.Local, "command", type, args);
        var draft = (await Run("start_draft", new() { ["project_id"] = "project", ["cwd"] = repo.Root })).Required("content");
        var state = host.Session(draft);
        await Run("set_draft_workspace", new()
        {
            ["session_id"] = draft, ["mode"] = Data("""{"kind":"new_worktree","base":"does-not-exist"}""")
        });
        await Run("schedule_turn", new()
        {
            ["session_id"] = draft, ["text"] = "Only on this branch", ["attachment_paths"] = new JsonArray(),
            ["due"] = new JsonObject { ["at_unix_secs"] = Wire.Now / 1000 }
        });
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(30));
        while (!await host.OnHostAsync(() => (bool?)state.Extras["queue_held"] == true)) await Task.Delay(20, timeout.Token);
        Assert.AreEqual(repo.Root, state.Cwd);
        Assert.IsNotNull(state.Meta["draft_text"]);
        Assert.IsNull(state.Meta["worktree"]);
        Assert.IsEmpty(state.Records);
        Assert.AreEqual("new_worktree", (string?)state.Status["draft_workspace"]?["kind"]);
        Assert.AreEqual("does-not-exist", (string?)state.Status["draft_workspace"]?["base"]);
        Assert.AreEqual("Only on this branch", (string?)state.Extras["queue"]?[0]?["text"]);
        Assert.AreEqual("", await repo.Git("status", "--porcelain"));
        await Run("set_draft_workspace", new()
        {
            ["session_id"] = draft, ["mode"] = Data("""{"kind":"new_worktree","base":"main"}""")
        });
        await Run("steer_queued", new() { ["session_id"] = draft, ["id"] = state.Extras["queue"]?[0]?["id"]?.DeepClone() });
        while (!await host.OnHostAsync(() => state.Records.Any(row => (string?)row["event"]?["type"] == "provider_start_failed")))
            await Task.Delay(20, timeout.Token);
        Assert.AreNotEqual(repo.Root, state.Cwd);
        Assert.AreEqual("Only on this branch", (string?)state.Extras["queue"]!.AsArray().Single()?["text"]);
        await Run("delete_session", new() { ["session_id"] = draft, ["remove_worktree"] = true });
    }
}
