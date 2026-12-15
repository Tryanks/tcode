using System.Globalization;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class GrokSession(SessionBinding binding) : AcpSession(binding)
{
    private readonly Dictionary<string, long> windows = [];
    private readonly Dictionary<long, string> promptTexts = [];
    private readonly List<(string Text, string Request)> steers = [];
    private long? nextPrompt;
    private string? authentication;
    private long? Window => Model is not null && windows.TryGetValue(Model, out var size) ? size : null;
    protected override bool ClientServices => false;

    protected override HarnessCommand Prepare()
    {
        var args = new List<string> { "--permission-mode", Options.Selected("permissionMode") ?? "default", "agent" };
        if (Model is not null) args.AddRange(["--model", Model]);
        if ((Options.Selected("reasoningEffort") ?? Options.Selected("acp:cfg:reasoning_effort")) is { } effort)
            args.AddRange(["--reasoning-effort", effort]);
        return Command with { Arguments = [.. args, .. Command.Arguments, "stdio"] };
    }

    protected override string AuthError()
        => "Grok requires authentication. " + (authentication is null ? "" : authentication + " ") +
            "Set XAI_API_KEY for Grok in Harnesses or sign in with grok login.";

    private JsonArray ReadModels()
    {
        var state = Initialization.Object("_meta").Object("modelState");
        var current = state.Text("currentModelId");
        Model ??= current;
        var entries = new JsonArray();
        foreach (var row in state.Rows("availableModels"))
        {
            if (row.Text("modelId") is not { } id) continue;
            if (row.Object("_meta").Number("totalContextTokens") is { } tokens) windows[id] = tokens;
            entries.Add(ModelSpec(id, row.Text("name"), current == id));
        }
        return entries;
    }

    internal override async Task<(JsonArray Models, JsonArray Options)> ProbeAsync(CancellationToken cancel)
    {
        await ConnectAsync(cancel);
        return (ReadModels(), []);
    }

    protected override async Task<JsonObject> EstablishAsync(CancellationToken cancel)
    {
        var catalog = ReadModels();
        if (catalog.Count > 0) Emit(AgentKind.ProviderModels, new JsonObject { ["models"] = catalog });
        if (Initialization.Rows("authMethods").Any(row => row.Text("id") == "xai.api_key"))
        {
            try { await Pipe.RequestAsync("authenticate", new JsonObject { ["methodId"] = "xai.api_key" }, cancel); }
            catch (RpcFailure e) { authentication = e.Message; }
        }
        var source = Resume("session_id");
        if (source is not null && ForkPoint is not null)
        {
            if (ForkPoint == "branch") throw new NotSupportedException("Grok does not keep alternate branches.");
            var fork = await Pipe.RequestAsync("_x.ai/session/fork", ForkParameters(source, Cwd, Checkpoint), cancel);
            source = fork.Required("newSessionId");
        }
        var initialized = await OpenNativeAsync(source is null ? "session/new" : "session/resume", source, cancel, true);
        if (source is null) nextPrompt = 0;
        else
        {
            try
            {
                var points = await PointsAsync(cancel);
                nextPrompt = points.Rows("rewind_points").Select(row => row.Number("prompt_index") ?? -1).DefaultIfEmpty(-1).Max() + 1;
            }
            catch (RpcFailure e) { Warn($"Grok rewind points are unavailable. {e.Message}"); }
        }
        return initialized;
    }

    internal static JsonObject ForkParameters(string id, string cwd, string? before)
    {
        var result = new JsonObject { ["sourceSessionId"] = id, ["sourceCwd"] = cwd, ["newCwd"] = cwd };
        if (before is not null)
        {
            if (!PromptIndex(before, out var index) || index == 0)
                throw new ProtocolException("cannot_cut_here", "Grok cannot fork before a session's first prompt.");
            result["targetPromptIndex"] = index - 1;
        }
        return result;
    }

    private static bool PromptIndex(string checkpoint, out long index)
        => long.TryParse(checkpoint, NumberStyles.None, CultureInfo.InvariantCulture, out index);

    private Task<JsonObject> PointsAsync(CancellationToken cancel)
        => Pipe.RequestAsync("_x.ai/rewind/points", new JsonObject { ["sessionId"] = NativeId }, cancel);

    protected override async Task HandleAsync(SessionCommand command, CancellationToken cancel)
    {
        switch (command.Kind)
        {
            case SessionVerb.Steer:
                var text = command.Fields.Text("text") ?? "";
                string request = command.Fields.Required("request_id");
                if (TurnId is null) { Steered(request, false); return; }
                steers.Add((text, request));
                try
                {
                    await InterjectAsync(text, cancel);
                }
                catch (RpcFailure e)
                {
                    if (steers.Remove((text, request))) Steered(request, false);
                    Warn($"Grok did not accept this message. {e.Message}");
                }
                break;
            case SessionVerb.Rewind:
            case SessionVerb.PreviewRewind:
                await RewindAsync(command, cancel);
                break;
            default: await base.HandleAsync(command, cancel); break;
        }
    }

    private async Task RewindAsync(SessionCommand command, CancellationToken cancel)
    {
        var fields = RewindFields(command.Fields);
        var mode = fields.Text("mode");
        if (!PromptIndex(fields.Required("checkpoint_id"), out var index))
        {
            RefuseRewind(command, "target_not_found", "Grok needs a numbered prompt.");
            return;
        }
        var apply = command.Kind == SessionVerb.Rewind;
        if (apply)
        {
            if (TurnId is not null)
            {
                await SendAsync(new(SessionVerb.Interrupt, new JsonObject()), cancel);
                using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancel, Stopping);
                deadline.CancelAfter(TimeSpan.FromSeconds(30));
                while (TurnId is not null) await Task.Delay(25, deadline.Token);
            }
            var points = await PointsAsync(cancel);
            var point = points.Rows("rewind_points").FirstOrDefault(row => row.Number("prompt_index") == index);
            if (point is null) { RefuseRewind(command, "target_not_found"); return; }
            if (point.Text("prompt_preview") is { } preview && promptTexts.TryGetValue(index, out var text) &&
                !text.Contains((preview.EndsWith("...", StringComparison.Ordinal) ? preview[..^3] : preview).Trim(), StringComparison.Ordinal))
            {
                RefuseRewind(command, "conversation_changed", $"Grok's rewind point {index} has changed.");
                return;
            }
        }
        var response = await Pipe.RequestAsync("_x.ai/rewind/execute", new JsonObject
        {
            ["sessionId"] = NativeId, ["targetPromptIndex"] = index, ["force"] = apply,
            ["mode"] = mode switch { "files" => "files_only", "conversation" => "conversation_only", "files_and_conversation" => "all",
                _ => throw new NotSupportedException("Unsupported rewind mode.") }
        }, cancel);
        var conflicts = response.Rows("conflicts").Any();
        var error = response.Text("error");
        if (apply ? !response.Flag("success") : error is not null && !conflicts)
        {
            RefuseRewind(command, conflicts ? "conflicts" : error?.StartsWith("Cannot rewind to prompt", StringComparison.Ordinal) == true ?
                "target_not_found" : "other", error);
            return;
        }
        if (!apply)
        {
            fields["result"] = Wire.Tag("ready", Preview(response));
            Emit(AgentKind.RewindPreviewed, fields);
            return;
        }
        if (mode != "files")
        {
            nextPrompt = index;
            foreach (var key in promptTexts.Keys.Where(key => key >= index).ToArray()) promptTexts.Remove(key);
            fields["prefill"] = response.Text("prompt_text");
        }
        if (mode != "conversation")
            fields["files"] = new JsonObject { ["files"] = response.Strings("reverted_files").Select(path => new JsonObject { ["path"] = path }).Copies() };
        fields["later_history"] = "truncated";
        Emit(AgentKind.RewindCompleted, fields);
    }

    internal static JsonObject Preview(JsonObject result)
    {
        var files = result.Strings("clean_files").Select(path => new JsonObject { ["path"] = path }).Copies();
        var conflicts = new JsonArray();
        foreach (var entry in result.Rows("conflicts"))
        {
            if (entry.Text("path") is not { } path) continue;
            var kind = entry.Text("conflict_type");
            files.Add(new JsonObject { ["path"] = path });
            conflicts.Add(new JsonObject
            {
                ["path"] = path, ["kind"] = kind is "modified_externally" or "created_externally" or "deleted_externally" ? kind : "other"
            });
        }
        return new JsonObject { ["files"] = new JsonObject { ["files"] = files }, ["conflicts"] = conflicts };
    }

    private Task InterjectAsync(string text, CancellationToken cancel)
        => Pipe.RequestAsync("_x.ai/interject", new JsonObject { ["sessionId"] = NativeId, ["text"] = text }, cancel);

    protected override async Task ReplyToApprovalAsync(JsonNode id, JsonObject kind, JsonObject response, CancellationToken cancel)
    {
        if (kind.Text("kind") == "plan" && kind.Trimmed("markdown") is null && response.Text("feedback") is { Length: > 0 } note)
        {
            await InterjectAsync(note, cancel);
            response.Remove("feedback");
        }
        await base.ReplyToApprovalAsync(id, kind, response, cancel);
    }

    internal static JsonObject PlanDecision(JsonNode? decision)
    {
        var result = new JsonObject
        {
            ["outcome"] = Decision(decision) switch { "approve" => "approved", "keep_planning" => "cancelled", _ => "abandoned" }
        };
        if (decision.Text("feedback") is { } feedback)
        {
            result["outcome"] = "cancelled";
            result["feedback"] = feedback;
        }
        return result;
    }

    protected override bool HandleRequest(JsonNode id, string method, JsonObject data)
    {
        if (method == "_x.ai/exit_plan_mode")
        {
            AskPlan(id, data, "planContent", new JsonArray(ApprovalChoice("approve", "Approve", "allow_once"),
                ApprovalChoice("keep_planning", "Keep planning", "reject_once"),
                ApprovalChoice("abandon", "Abandon", "reject_always")), PlanDecision);
            return true;
        }
        if (method != "_x.ai/ask_user_question") return false;
        if (data["questions"] is not JsonArray) throw new ArgumentException("Missing Grok questions.");
        var prompts = data.Rows("questions").Where(row => row.Text("question") is not null)
            .Select(row => ProviderContent.Question(row.Required("question"), row.Required("question"), row.Text("header") ?? "",
                row["options"], row.Flag("multiSelect"))).Copies();
        AskQuestions(id, prompts, answers =>
        {
            if (answers is null) return new JsonObject { ["outcome"] = "cancelled" };
            var result = new JsonObject();
            foreach (var (key, value) in answers) result[key] = StringArray(ProviderContent.Answers(value));
            return new JsonObject { ["outcome"] = "accepted", ["answers"] = result };
        });
        return true;
    }
}
