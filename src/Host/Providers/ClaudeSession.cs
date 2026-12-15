using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class ClaudeSession(SessionBinding binding, ClaudeModels models) : PipeSession(binding)
{
    private readonly Dictionary<string, JsonObject> worktrees = [];
    private readonly Dictionary<string, JsonObject> previews = [];
    private readonly List<string> steers = [];
    private readonly Dictionary<string, string> steerIds = [];
    private readonly HashSet<string> knownWorktrees = binding.Launch.Extras.Strings("worktrees").ToHashSet();
    private readonly ClaudePlan plan = new(binding.Launch.Extras?["plan_steps"] as JsonArray);
    private string? instructionsFile;
    private string? mode;
    private string? unavailable;
    private JsonArray background = [];
    private JsonObject? goal;
    private string Config => Profile.ConfigDirectory(Command);

    internal static HarnessCommand Prepare(HarnessCommand command) => command with
    {
        Environment = new Dictionary<string, string>(command.Environment)
        {
            ["CLAUDECODE"] = "", ["CLAUDE_CODE_ENTRYPOINT"] = "",
            ["CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING"] = "true", ["CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS"] = "1"
        },
        Arguments = ["--print", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"]
    };

    internal static string PermissionMode(string requested, IReadOnlyList<string> extra)
    {
        for (int i = 0; i < extra.Count; i++)
        {
            if (extra[i] == "--permission-mode" && i + 1 < extra.Count) requested = extra[++i];
            else if (extra[i].StartsWith("--permission-mode=", StringComparison.Ordinal)) requested = extra[i]["--permission-mode=".Length..];
        }
        return requested;
    }

    internal override async Task StartAsync(CancellationToken cancel)
    {
        var requested = Options.Selected("permissionMode") ?? "default";
        mode = PermissionMode(requested, Command.Arguments);
        var args = new List<string> { "--include-partial-messages", "--permission-prompt-tool", "stdio",
            "--permission-mode", requested, "--allow-dangerously-skip-permissions", "--replay-user-messages" };
        var launch = models.Resolve(Model, Options);
        if (launch.Id is { } id) args.AddRange(["--model", id]);
        if (launch.Effort is { } effort) args.AddRange(["--effort", effort]);
        if (launch.Flags.Count > 0) args.AddRange(["--settings", launch.Flags.ToJsonString()]);
        if (Resume("session_id") is { } resume)
        {
            args.AddRange(["--resume", resume]);
            if (ForkPoint == "branch") throw new ProtocolException("invalid_fork", "Claude has no branch for this fork point.");
            if (ForkPoint is not null) args.Add("--fork-session");
            if (Checkpoint is { } checkpoint)
            {
                var anchor = await Task.Run(() => File.ReadLines(Transcript(resume) ?? throw new FileNotFoundException("The Claude history file is unavailable."))
                    .Where(line => line.Contains(checkpoint, StringComparison.Ordinal))
                    .Select(ParseObject).FirstOrDefault(entry => entry.Text("uuid") == checkpoint).Text("parentUuid"), cancel);
                if (anchor is null) throw new ProtocolException("cannot_cut_here", "Claude cannot fork before this message.");
                args.AddRange(["--resume-session-at", anchor]);
            }
        }
        if (Servers.Count > 0) args.AddRange(["--mcp-config", ProviderContent.ClaudeServers(Servers).ToJsonString()]);
        if (Launch.Instructions is { Length: > 0 } instructions)
        {
            instructionsFile = Path.Combine(DataDirectory, $"claude-context-{Guid.NewGuid():N}.md");
            await PrivateFile.WriteAsync(instructionsFile, instructions, cancel);
            args.AddRange(["--append-system-prompt-file", instructionsFile]);
        }
        var command = Prepare(Command).Append(args).Append(Command.Arguments);
        await OpenAsync(command with { Secrets = [.. command.Secrets, .. Servers.Select(server => server.Bearer)] }, cancel);
        var hooks = new JsonObject();
        foreach (string operation in new[] { "Create", "Remove" })
            hooks["Worktree" + operation] = new JsonArray(new JsonObject
            {
                ["hookCallbackIds"] = new JsonArray("tcode-worktree-" + operation.ToLowerInvariant()), ["onFailure"] = "block"
            });
        var initial = await ControlAsync("initialize", new JsonObject { ["hooks"] = hooks }, cancel);
        Commands(initial);
        Observe(SettingsAsync());
    }

    private string? Transcript(string id)
    {
        var projects = Path.Combine(Config, "projects");
        if (!AccountFiles.FileName(id) || !Directory.Exists(projects)) return null;
        return Directory.EnumerateDirectories(projects).Select(dir => Path.Combine(dir, id + ".jsonl")).FirstOrDefault(File.Exists);
    }

    private async Task SettingsAsync()
    {
        var response = await ControlAsync("get_settings", new(), Stopping);
        var applied = response.Object("applied");
        if (applied.Text("model") is { } current) SessionModel(current);
        if (applied is not null)
        {
            var effort = applied.Flag("ultracode") ? "ultracode" : applied.Text("effort");
            ReportOptions([], new JsonArray(Selection("reasoningEffort", effort)));
        }
        if (response.Object("effective") is { } settings && !settings.ContainsKey("bashEditDiffEnabled"))
            await ControlAsync("apply_flag_settings", new JsonObject { ["settings"] = new JsonObject { ["bashEditDiffEnabled"] = true } }, Stopping);
    }

    private void Permissions()
    {
        var permission = ProviderCapabilities.Permission("claude_code")!;
        var choices = permission["options"]!.AsArray();
        if (unavailable is not null && choices.FirstOrDefault(choice => choice.Text("value") == "auto") is JsonObject auto)
            auto["unavailable"] = unavailable;
        if (!choices.Any(option => option.Text("value") == mode) && mode is not null)
        {
            var current = Choice(mode, mode);
            current["unavailable"] = "Reported by Claude";
            choices.Add(current);
        }
        ReportOptions(new JsonArray(permission), new JsonArray(Selection("permissionMode", mode)));
    }

    internal static void Response(JsonPipe pipe, JsonObject message)
    {
        if (message.Object("response") is not { } response || response.Text("request_id") is not { } id) return;
        pipe.Complete(id, response["response"], response.Text("subtype") == "error"
            ? new RpcFailure(response.Text("error") ?? "Claude rejected the request.") : null);
    }

    internal static async Task<JsonObject> RequestAsync(JsonPipe pipe, string subtype, JsonObject data, CancellationToken cancel)
    {
        var id = Guid.NewGuid().ToString();
        data["subtype"] = subtype;
        var response = await pipe.ExchangeAsync(id, new JsonObject { ["type"] = "control_request", ["request_id"] = id, ["request"] = data }, cancel);
        return response as JsonObject ?? new JsonObject();
    }

    private Task<JsonObject> ControlAsync(string subtype, JsonObject data, CancellationToken cancel)
        => RequestAsync(Pipe, subtype, data, cancel);

    internal override Task<JsonObject> UsageAsync(CancellationToken cancel) => ControlAsync("get_usage", new(), cancel);

    private Task RespondAsync(string id, JsonObject? body, CancellationToken cancel, string? error = null)
    {
        var response = new JsonObject { ["subtype"] = error is null ? "success" : "error", ["request_id"] = id };
        if (error is not null) response["error"] = error;
        else response["response"] = body;
        return Pipe.WriteAsync(new JsonObject { ["type"] = "control_response", ["response"] = response }, cancel);
    }

    private JsonObject Message(JsonObject fields)
    {
        var (text, attachments) = ProviderContent.Fold(fields, file => file.Image || file.Pdf || file.Contents is not null, Warn);
        var content = new JsonArray(new JsonObject { ["type"] = "text", ["text"] = text });
        foreach (var file in attachments)
        {
            bool binary = file.Image || file.Pdf;
            var block = new JsonObject
            {
                ["type"] = file.Image ? "image" : "document", ["source"] = new JsonObject
                {
                    ["type"] = binary ? "base64" : "text", ["media_type"] = binary ? file.MediaType : "text/plain",
                    ["data"] = binary ? file.Data : file.Contents
                }
            };
            if (!file.Image && file.Source is { } path) block["title"] = Path.GetFileName(path);
            content.Add(block);
        }
        return new JsonObject
        {
            ["type"] = "user", ["session_id"] = "", ["parent_tool_use_id"] = null,
            ["message"] = new JsonObject { ["role"] = "user", ["content"] = content }
        };
    }

    protected override async Task HandleAsync(SessionCommand command, CancellationToken cancel)
    {
        var data = command.Fields;
        switch (command.Kind)
        {
            case SessionVerb.SendTurn:
                awaitingCheckpoint = true;
                await Pipe.WriteAsync(Message(data), cancel);
                Begin();
                break;
            case SessionVerb.Steer:
                var steer = Message(data);
                var uuid = Guid.NewGuid().ToString();
                var request = data.Required("request_id");
                steer["uuid"] = uuid;
                steerIds.Add(uuid, request);
                steers.Add(request);
                try { await Pipe.WriteAsync(steer, cancel); }
                catch
                {
                    steerIds.Remove(uuid);
                    if (steers.Remove(request)) Steered(request, false);
                    throw;
                }
                break;
            case SessionVerb.Interrupt: await ControlAsync("interrupt", new(), cancel); break;
            case SessionVerb.Compact:
            case SessionVerb.SetGoal:
            case SessionVerb.ClearGoal:
                if (command.Kind == SessionVerb.ClearGoal && goal.Text("status") is "blocked" or "complete") { SetGoal(null); break; }
                var slash = command.Kind switch
                {
                    SessionVerb.Compact => "/compact", SessionVerb.ClearGoal => "/goal clear",
                    _ when data.Text("status") is null or "active" => "/goal " + data.Required("objective"),
                    _ => throw Unsupported(command)
                };
                await Pipe.WriteAsync(Message(new JsonObject { ["text"] = slash }), cancel);
                Begin();
                break;
            case SessionVerb.SetOption when data.Text("id") == "permissionMode":
                var requested = data.Required("value");
                try
                {
                    var result = await ControlAsync("set_permission_mode", new JsonObject { ["mode"] = requested }, cancel);
                    mode = result.Text("permissionMode") ?? result.Text("mode") ?? requested;
                    if (mode == "auto") unavailable = null;
                    SetSelection("permissionMode", mode);
                }
                catch (RpcFailure e)
                {
                    if (requested == "auto") unavailable = e.Message;
                    Warn(e.Message);
                }
                Permissions();
                break;
            case SessionVerb.SetOption:
            case SessionVerb.ApplySettings:
                await ApplyAsync(data, cancel);
                break;
            case SessionVerb.StopBackgroundTask:
                var tasks = data.Text("task_id") is { } taskId ? [taskId] : background.Select(t => t.Text("id")).OfType<string>().ToArray();
                foreach (var id in tasks) await ControlAsync("stop_task", new JsonObject { ["task_id"] = id }, cancel);
                break;
            case SessionVerb.MoveToBackground:
                await MoveTaskAsync(data.Required("item_id"), cancel);
                break;
            case SessionVerb.PreviewRewind:
            case SessionVerb.Rewind:
                await RewindAsync(command, cancel);
                break;
            case SessionVerb.RespondWorktree:
                await WorktreeReplyAsync(data, cancel);
                break;
            default: throw Unsupported(command);
        }
    }

    private async Task ApplyAsync(JsonObject data, CancellationToken cancel)
    {
        var previous = models.Resolve(Model, Options);
        var next = data["option_selections"] as JsonArray ?? (JsonArray)Options.DeepClone();
        if (data.Text("id") is { } id)
        {
            for (int i = next.Count - 1; i >= 0; i--) if (next[i].Text("id") == id) next.RemoveAt(i);
            next.Add(Selection(id, data["value"]));
        }
        var target = models.Resolve(data.ContainsKey("model") ? data.Text("model") : Model, next);
        if (previous.Flags.Number("autoCompactWindow") != target.Flags.Number("autoCompactWindow")
            || !JsonNode.DeepEquals(previous.Flags["alwaysThinkingEnabled"], target.Flags["alwaysThinkingEnabled"]))
        { Applied(false); return; }
        var fields = new JsonObject();
        foreach (var flag in new[] { "fastMode", "ultracode" })
            if (previous.Flags.Flag(flag) != target.Flags.Flag(flag)) fields[flag] = target.Flags.Flag(flag);
        if (previous.Effort != target.Effort) fields["effortLevel"] = target.Effort;
        try
        {
            if (previous.Id != target.Id) await ControlAsync("set_model", new JsonObject { ["model"] = target.Id }, cancel);
            if (fields.Count > 0) await ControlAsync("apply_flag_settings", new JsonObject { ["settings"] = fields }, cancel);
            UpdateSettings(data);
            Applied(true);
            Observe(SettingsAsync());
        }
        catch (RpcFailure e) { Warn(e.Message); Applied(false); }
    }

    private async Task WorktreeReplyAsync(JsonObject data, CancellationToken cancel)
    {
        var key = data.Required("request_id");
        if (!worktrees.Remove(key, out var request)) throw new ProtocolException("unknown_worktree", "This worktree request has expired.");
        var answer = data.Object("answer") ?? throw new ProtocolException("invalid_worktree", "Missing worktree result.");
        if (answer.Text("kind") == "ready" && request.Text("kind") == "create")
        {
            var path = answer.Required("path");
            knownWorktrees.Add(path);
            if (request.Text("name") is { } name && name.StartsWith("agent-"))
                childTrees[name["agent-".Length..]] = (request.Text("cwd") ?? Cwd, path);
            await RespondAsync(key, new JsonObject { ["hookSpecificOutput"] = new JsonObject
                { ["hookEventName"] = "WorktreeCreate", ["worktreePath"] = path } }, cancel);
        }
        else if (answer.Text("kind") == "removed" && request.Text("kind") == "remove") await RespondAsync(key, new(), cancel);
        else await RespondAsync(key, null, cancel, answer.Text("error") ?? "Unable to prepare the worktree.");
        Emit(AgentKind.WorktreeResolved, new JsonObject { ["request_id"] = key, ["request"] = request.Copy(), ["answer"] = answer.Copy() });
    }

    private async Task RewindAsync(SessionCommand command, CancellationToken cancel)
    {
        var outcome = RewindFields(command.Fields);
        string checkpoint = outcome.Required("checkpoint_id"), requested = outcome.Required("mode");
        bool dry = command.Kind == SessionVerb.PreviewRewind;
        JsonObject? failure = null;
        if (requested != "conversation")
        {
            if (!dry && Running) { Interrupted = true; await ControlAsync("interrupt", new(), cancel); }
            var request = new JsonObject { ["user_message_id"] = checkpoint };
            if (dry) request["dry_run"] = true;
            try
            {
                var data = await ControlAsync("rewind_files", request, cancel);
                if (!data.Flag("canRewind", true)) throw new RpcFailure(data.Text("error") ?? "No file checkpoint.");
                var files = !dry && previews.Remove(checkpoint, out var known) ? known : new JsonObject
                {
                    ["files"] = data.Strings("filesChanged").Select(path => new JsonObject { ["path"] = path }).Copies(),
                    ["insertions"] = data.Number("insertions"), ["deletions"] = data.Number("deletions")
                };
                files["skipped_links"] = data.Number("skippedLinks") ?? 0;
                if (dry) previews[checkpoint] = files.Copy();
                outcome["files"] = files;
            }
            catch (RpcFailure e)
            {
                string reason = e.Message.Contains("No file checkpoint") ? "nothing_to_restore" :
                    e.Message.Contains("not enabled") ? "unsupported" : "other";
                if (dry || requested == "files") { RefuseRewind(command, reason, e.Message); return; }
                failure = new JsonObject { ["reason"] = reason, ["detail"] = e.Message };
                outcome["mode"] = "conversation";
            }
        }
        if (dry)
        {
            outcome["result"] = Wire.Tag("ready", new JsonObject { ["files"] = outcome["files"]?.DeepClone() ?? new JsonObject { ["files"] = new JsonArray() } });
            outcome.Remove("files");
            Emit(AgentKind.RewindPreviewed, outcome);
            return;
        }
        if (requested != "files")
        {
            try
            {
                var request = new JsonObject
                {
                    ["target_message_uuid"] = checkpoint, ["interrupt_if_running"] = true, ["allow_summarized_target"] = true
                };
                if (command.Fields.Text("last_seen_checkpoint") is { } seen) request["last_seen_user_message_uuid"] = seen;
                var data = await ControlAsync("rewind_conversation", request, cancel);
                if (!data.Flag("rewound")) throw new RpcFailure(data.Text("reason") ?? "Unable to rewind this conversation.");
                outcome["prefill"] = data.Trimmed("prefillText");
            }
            catch (RpcFailure e)
            {
                var reason = e.Message switch
                {
                    "commands_queued" or "prompt_pending" => "busy",
                    "turn_running" or "target_not_found" or "usage_limited" or "expired" => e.Message,
                    "stale_target" or "unseen_later_turn" or "state_changed" => "conversation_changed",
                    "poll_tool_result_target" or "target_splits_tool_call" or "delivered_poll_events_in_range" => "cannot_cut_here",
                    "persist_failed" => "save_failed",
                    _ => "other"
                };
                if (outcome["files"] is null) { RefuseRewind(command, reason, e.Message); return; }
                failure = new JsonObject { ["reason"] = reason, ["detail"] = e.Message };
                outcome["mode"] = "files";
            }
        }
        if (failure is not null) outcome["incomplete"] = new JsonObject { ["requested"] = requested, ["failure"] = failure };
        outcome["later_history"] = "truncated";
        Emit(AgentKind.RewindCompleted, outcome);
    }

    protected override async ValueTask CloseAsync()
    {
        try { await base.CloseAsync(); }
        finally { if (instructionsFile is not null) File.Delete(instructionsFile); }
    }
}
