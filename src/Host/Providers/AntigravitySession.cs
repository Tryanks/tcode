using System.Diagnostics;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class AntigravitySession(SessionBinding binding) : AcpSession(binding)
{
    private readonly HashSet<string> knownServers = [];
    private readonly HashSet<string> recorded = [];
    private readonly HashSet<string> active = [];
    private readonly HashSet<string> background = [];
    private readonly Dictionary<string, Task> enrichments = [];
    private readonly Stopwatch silence = new();
    private AntigravityJournal? journal;
    private string? checkpoint;
    private JsonObject? append;
    private bool proactive;
    private bool proactiveUsage;
    private bool resumed;

    protected override bool AcceptsMcp => true;
    private string StateDirectory => Profile.StateDirectory(Command);

    internal static IReadOnlyList<string> LaunchArgs(bool servers, bool fullAccess, IReadOnlyList<string> extra)
    {
        var args = new List<string> { "acp" };
        if (servers && !extra.Contains("--process-per-session")) args.Add("--process-per-session");
        if (fullAccess && !extra.Contains("--dangerously-skip-permissions")) args.Add("--dangerously-skip-permissions");
        return [.. args, .. extra];
    }

    protected override HarnessCommand Prepare()
    {
        var args = LaunchArgs(Servers.Count > 0, Options.Selected("mode") == "full-access", Command.Arguments);
        if (args.Contains("--dangerously-skip-permissions")) Registry.OverrideMode();
        return Command with { Arguments = args };
    }

    internal static JsonObject? AppendMeta(JsonObject capabilities, string? instructions, IEnumerable<string>? servers = null)
    {
        var settings = new JsonObject();
        if (!string.IsNullOrWhiteSpace(instructions) && capabilities.Object("_meta").Object("antigravity").Object("systemPrompt").Flag("append"))
            settings["systemPrompt"] = new JsonObject { ["append"] = instructions };
        var eager = StringArray(servers ?? []);
        if (eager.Count > 0) settings["eagerMcpServers"] = eager;
        return settings.Count == 0 ? null : new JsonObject { ["antigravity"] = settings };
    }

    protected override JsonObject SessionParameters(string? session)
    {
        var args = base.SessionParameters(session);
        if (append is not null) args["_meta"] = append.Copy();
        return args;
    }

    protected override string AuthError() => "Antigravity is signed out. Sign in with Google or set GEMINI_API_KEY in Harnesses.";

    protected override async Task<bool> AuthenticateAsync(CancellationToken cancel)
    {
        var key = Command.Environment.GetValueOrDefault("GEMINI_API_KEY") ?? Environment.GetEnvironmentVariable("GEMINI_API_KEY");
        if (string.IsNullOrWhiteSpace(key)) return false;
        await Pipe.RequestAsync("authenticate", new JsonObject { ["methodId"] = "gemini-api-key" }, cancel);
        return true;
    }

    internal async Task<bool> SignedInAsync(CancellationToken cancel)
    {
        await ConnectAsync(cancel);
        try { await OpenNativeAsync("session/new", null, cancel); return true; }
        catch (ProtocolException e) when (e.Code == "provider_not_authenticated") { return false; }
    }

    internal async Task LogoutAsync(CancellationToken cancel)
    {
        await ConnectAsync(cancel);
        if (Capabilities.Object("auth")?["logout"] is null)
            throw new NotSupportedException("This Antigravity version requires /logout in agy.");
        await Pipe.RequestAsync("logout", new(), cancel);
    }

    internal override async Task<(JsonArray Models, JsonArray Options)> ProbeAsync(CancellationToken cancel)
    {
        await ConnectAsync(cancel);
        Registry.Ingest(await OpenNativeAsync("session/new", null, cancel));
        var models = Registry.Models;
        foreach (var row in models.OfType<JsonObject>())
        {
            var current = Registry;
            if (!row.Flag("is_default"))
            {
                if (Registry.Get(AcpOptions.ModelId)?.ConfigId is not { } config) continue;
                try
                {
                    var result = await Pipe.RequestAsync("session/set_config_option", new JsonObject
                    {
                        ["sessionId"] = NativeId, ["configId"] = config, ["value"] = row.Text("id")
                    }, cancel);
                    current = new AcpOptions("antigravity");
                    current.Ingest(result);
                }
                catch (RpcFailure e) { Warn($"Could not read options for {row.Text("id")}. {e.Message}"); continue; }
            }
            row["options"] = current.Descriptors.OfType<JsonObject>().Where(option => option.Text("role") != "permission").Copies();
        }
        return (models, Registry.Descriptors);
    }

    protected override async Task<JsonObject> EstablishAsync(CancellationToken cancel)
    {
        if (ForkPoint is not null) throw new NotSupportedException("Antigravity requires relayed history to fork.");
        knownServers.UnionWith(Servers.Select(server => server.Name));
        try
        {
            var servers = await NativeMcp.ListAsync(Profile, Command, cancel);
            knownServers.UnionWith(servers.Select(server => server.Text("name")).OfType<string>());
        }
        catch (Exception e) when (e is IOException or InvalidDataException or UnauthorizedAccessException) { Warn(e.Message); }
        append = AppendMeta(Capabilities, Launch.Instructions, Servers.Select(server => server.Name));
        if (append?["antigravity"]?["systemPrompt"] is null && !string.IsNullOrWhiteSpace(Launch.Instructions))
            Warn("Antigravity did not advertise appended session instructions. Tcode could not attach them.");
        if (Resume("session_id") is { } session)
        {
            foreach (string method in new[] { "session/resume", "session/load" })
            {
                if (method == "session/resume" ? Capabilities.Object("sessionCapabilities")?["resume"] is null : !Capabilities.Flag("loadSession"))
                    continue;
                try
                {
                    var result = await OpenNativeAsync(method, session, cancel);
                    resumed = true;
                    return result;
                }
                catch (RpcFailure error) { Warn(error.Message); }
            }
            Warn("Antigravity could not resume the previous conversation. Starting a new one.");
        }
        return await OpenNativeAsync("session/new", null, cancel);
    }

    protected override async Task ReadyAsync(CancellationToken cancel)
    {
        journal = new AntigravityJournal(DataDirectory, Launch.SessionId);
        if (!AccountFiles.FileName(NativeId)) throw new InvalidDataException("Antigravity returned an invalid conversation id.");
        await StartMonitorAsync(cancel);
        Observe(MonitorAsync());
        Observe(WatchdogAsync());
    }

    private async Task WatchdogAsync()
    {
        while (!Stopping.IsCancellationRequested)
        {
            await Task.Delay(TimeSpan.FromMinutes(1), Stopping);
            if (TurnId is null) { silence.Reset(); continue; }
            if (HasRequests || active.Count > 0 || HasChildren || !silence.IsRunning) silence.Restart();
            if (silence.Elapsed < TimeSpan.FromMinutes(15)) continue;
            Error("Antigravity was silent for 15 minutes with no pending tool, question or subagent. The next message will restart it.");
            FlushText();
            Finish("failed");
            ForceStop();
            break;
        }
    }

    protected override void PromptAccepted(JsonObject fields)
    {
        silence.Restart();
        checkpoint = Guid.NewGuid().ToString();
        Emit(AgentKind.TurnCheckpoint, new JsonObject { ["turn_id"] = TurnId, ["checkpoint_id"] = checkpoint });
    }

    protected override async Task HandleAsync(SessionCommand command, CancellationToken cancel)
    {
        switch (command.Kind)
        {
            case SessionVerb.Steer:
                if (TurnId is not null) proactive = false;
                await SubmitPromptAsync(command.Fields, true, cancel);
                break;
            case SessionVerb.Interrupt:
                await base.HandleAsync(command, cancel);
                if (proactive)
                {
                    proactive = false;
                    FlushText();
                    Finish("interrupted");
                    seen = (await AntigravityRecord.ReadAsync(StateDirectory, NativeId, cancel))?.Index ?? seen;
                }
                break;
            case SessionVerb.Rewind:
            case SessionVerb.PreviewRewind:
                if (Running) { RefuseRewind(command, "turn_running"); return; }
                if (journal is not null) await journal.FlushAsync();
                var result = await AntigravityJournal.RewindAsync(DataDirectory, Launch.SessionId, command, cancel);
                Emit(result.Kind, result.Fields);
                break;
            default: await base.HandleAsync(command, cancel); break;
        }
    }

    protected override void Written(string file, string? before, string after)
    {
        if (checkpoint is not null && journal is not null) Observe(journal.RecordAsync(checkpoint, file, before, after, false));
        base.Written(file, before, after);
    }

    private void RecordChanges(string id, JsonObject tool)
    {
        if (checkpoint is null || journal is null || tool.Text("status") != "completed" || !recorded.Add(id)) return;
        foreach (var diff in tool.Rows("content"))
        {
            if (diff.Text("type") != "diff" || diff.Text("path") is not { } path || diff.Text("newText") is not { } after) continue;
            if (diff.Object("_meta") is { } meta && (meta.ContainsKey("details") || meta.ContainsKey("old_line") || meta.ContainsKey("new_line")))
                continue;
            Observe(journal.RecordAsync(checkpoint, Path.GetFullPath(path, Cwd), diff.Text("oldText"), after, true));
        }
    }

    protected override void Update(string session, JsonObject data)
    {
        silence.Restart();
        var type = data.Text("sessionUpdate");
        if (!Opening && TurnId is null)
        {
            var incoming = type switch
            {
                "agent_message_chunk" or "agent_thought_chunk" => data.Object("content") is { } block &&
                    (block.Text("type") != "text" || !string.IsNullOrEmpty(block.Text("text"))),
                "tool_call" or "tool_call_update" => data.Text("toolCallId") is { } id && !Calls.ContainsKey(id),
                _ => false
            };
            if (incoming)
            {
                proactive = true;
                proactiveUsage = false;
                Begin(NewId("proactive"));
            }
        }
        if (proactive && type == "usage_update") proactiveUsage = true;
        base.Update(session, data);
    }

    internal static string? McpName(string title, IEnumerable<string> servers)
    {
        if (title.StartsWith("Run ", StringComparison.Ordinal)) title = title[4..];
        if (!title.StartsWith("mcp_", StringComparison.Ordinal)) return null;
        string name = title[4..];
        foreach (var server in servers.OrderByDescending(server => server.Length))
        {
            var normalized = new string(server.Select(c => char.IsAsciiLetterOrDigit(c) ? c : '_').ToArray());
            if (name.Length > server.Length + 1 && (name.StartsWith(server + "_", StringComparison.Ordinal) ||
                name.StartsWith(normalized + "_", StringComparison.Ordinal)))
                return server + "/" + name[(server.Length + 1)..];
        }
        return null;
    }

    private static ToolDetails? LazyMcp(string title, JsonObject? input)
    {
        if (input.Trimmed("ServerName") is not { } server || input.Trimmed("ToolName") is not { } action ||
            title is not ("call_mcp_tool" or "Run call_mcp_tool") && title != "MCP Tool " + action ||
            input?["Arguments"] is not JsonObject args) return null;
        return new ToolDetails($"{server}/{action}", args, "other");
    }

    protected override ToolDetails DescribeTool(JsonObject tool)
    {
        string title = tool.Text("title") ?? "";
        if (LazyMcp(title, tool.Object("rawInput")) is { } lazy) return lazy;
        return McpName(title, knownServers) is { } name ? new(name, tool["rawInput"], "other") : base.DescribeTool(tool);
    }

    protected override void MapTool(string id, JsonObject tool, string? parent)
    {
        var title = tool.Text("title");
        var status = tool.Text("status");
        var input = tool.Object("rawInput");
        bool done = status is "completed" or "failed" or "cancelled";
        if (title == "Run invoke_subagent" && input is not null && Spawn(id, tool, input, parent)) return;
        if (title == "Run send_message" && input is not null) ChildMessage(id, input);
        if (title is "Run enter_plan_mode" or "Run exit_plan_mode")
        {
            FlushText();
            JsonObject? plan = title == "Run enter_plan_mode"
                ? new JsonObject { ["kind"] = "plan_mode_entered", ["reason"] = input.Trimmed("reason") }
                : input.Trimmed("plan") is { } text ? new JsonObject { ["kind"] = "plan", ["markdown"] = text } : null;
            if (plan is not null)
            {
                if (status == "failed") plan = ToolItem(title[4..], input, ToolError(tool), "failed");
                Item(id, plan, done, parent);
                return;
            }
        }
        RecordChanges(id, tool);
        if (done) active.Remove(id);
        else active.Add(id);
        base.MapTool(id, tool, parent);
        if (done && background.Remove(id)) Emit(AgentKind.BackgroundTasksChanged, new JsonObject { ["count"] = background.Count });
    }

    private static string? ToolError(JsonObject data)
    {
        var text = string.Join("\n", data.Rows("content").Select(piece => piece.Object("content").Trimmed("text")).OfType<string>());
        return text.Length == 0 ? data["rawOutput"]?.ToString() : text;
    }

    protected override void PresentTool(string id, JsonObject item, bool complete, string? parent)
    {
        const string indicator = "Showing binary file of type ";
        var family = item.Object("family");
        if (complete && item.Text("status") == "completed" && item["image_reads"] is null && family.Text("type") == "read" &&
            family.Trimmed("path") is { } path && item.Trimmed("output") is { } output && output.StartsWith(indicator, StringComparison.Ordinal))
        {
            var mime = output[indicator.Length..].Trim();
            if (mime.StartsWith("image/", StringComparison.Ordinal))
            {
                var task = AddImageAsync(Path.GetFullPath(path, Cwd), mime);
                enrichments[id] = task;
                Observe(task);
                return;
            }
        }
        Item(id, item, complete, parent);

        async Task AddImageAsync(string path, string mime)
        {
            var image = await ProviderContent.ImageAsync(path, mime, Stopping);
            if (image is not null) item["image_reads"] = new JsonArray(image);
            Item(id, item, true, parent);
        }
    }

    private void BackgroundTools()
    {
        int count = background.Count;
        foreach (var id in active)
            if (Calls.GetValueOrDefault(id).Text("title") != "Run ask_question" && background.Add(id))
                Background(id);
        if (background.Count != count) Emit(AgentKind.BackgroundTasksChanged, new JsonObject { ["count"] = background.Count });
    }

    protected override bool OutlivesTurn(string id, JsonObject entry)
        => entry.Text("parent_item_id") is not null || entry.Object("content").Text("kind") == "subagent" ||
            Calls.GetValueOrDefault(id).Text("title") == "Run ask_question";

    protected override async Task CompletePromptAsync(JsonObject? response, string? failure)
    {
        proactive = false;
        if (enrichments.Count > 0)
        {
            await Task.WhenAll(enrichments.Values.ToArray());
            enrichments.Clear();
        }
        await PollModelsAsync(true, Stopping);
        if (journal is not null)
            try { await journal.FlushAsync(); }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidDataException)
            { Warn($"Could not finish the write journal. {e.Message}"); }
        var last = await AntigravityRecord.ReadAsync(StateDirectory, NativeId, Stopping);
        if (response.Text("stopReason") == "end_turn" && !Interrupted && failure is null)
        {
            if (last is { Error: true } && seen is not null && last.Index > seen) failure = "Antigravity reported a failed planner step.";
            else BackgroundTools();
        }
        if (last?.Index is not null) seen = last.Index;
        await base.CompletePromptAsync(response, failure);
    }
}
