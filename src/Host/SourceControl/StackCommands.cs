using System.Text.Json.Nodes;
using Tcode.Host.Forges;

namespace Tcode.Host;

public sealed partial class SourceControlModule
{
    private readonly record struct StackId(string Host, string Repository, long Number)
    {
        internal PullKey Key(ulong number) => new(Host, Repository, number);

        internal static StackId Parse(JsonObject operation)
            => new(operation.Required("host"), operation.Required("repository"), operation.CountValue("stack") ?? 0);

        internal JsonObject? Shown(SessionState session)
        {
            var id = this;
            return PullRequestLinks.Visible(session).FirstOrDefault(link =>
                link["key"].Field("host") == id.Host && link["key"].Field("repository") == id.Repository &&
                link["stack"]?["stack"].CountValue("number") == id.Number)?["stack"]?["stack"]?.AsObject();
        }

        internal JsonObject Operation(JsonObject state)
            => new()
            {
                ["host"] = Host, ["repository"] = Repository, ["stack"] = Number,
                ["started_at"] = Wire.Now / 1000, ["kind"] = state
            };
    }

    private readonly HashSet<StackId> stackWriters = [];
    private readonly Dictionary<StackId, CancellationTokenSource> rebasing = [];

    private JsonObject[] StackOperations() => host.Sessions.Values.SelectMany(session =>
        session.Meta["pull_request_operations"].Rows()).DistinctBy(StackId.Parse).ToArray();

    private void SaveStack(StackId stack, JsonObject? operation)
    {
        foreach (var session in host.Sessions.Values.ToArray())
        {
            var stored = session.Meta["pull_request_operations"] as JsonArray;
            var previous = stored.Rows().FirstOrDefault(row => StackId.Parse(row) == stack);
            var show = operation != null && session.Meta["archived_at"] == null && stack.Shown(session) != null;
            if (previous == null && !show) continue;
            if (previous != null) stored!.Remove(previous);
            if (show) PullRequestLinks.Array(session.Meta, "pull_request_operations").Add(operation!.DeepClone());
            PullChanged(session);
        }
    }

    private void ReportStack(StackId stack, PullKey target, JsonArray numbers, JsonObject outcome, bool late = false)
    {
        foreach (var session in host.Sessions.Values)
        {
            if (stack.Shown(session) is not { } topology) continue;
            host.Notify("toast", Wire.Tag("pull_request_stack", new JsonObject
            {
                ["session_id"] = session.Id, ["target"] = target.ToJson(), ["stack"] = stack.Number,
                ["layers"] = numbers.DeepClone(), ["base"] = topology.Field("base"), ["result"] = outcome.DeepClone(), ["late"] = late
            }), session.Id);
            break;
        }
    }

    private void RefreshLayers(StackId stack, JsonArray numbers)
    {
        foreach (var item in numbers)
            if (ulong.TryParse(item?.ToString(), out var number)) RequestPull(stack.Key(number));
    }

    private async Task<JsonObject> StartStackAsync(SessionState session, PullForge service, JsonObject args, bool rebase, CancellationToken cancel)
    {
        var key = service.Key;
        var number = args.CountValue("stack") ?? throw ForgeFailure.Invalid("Missing stack number.");
        var stack = new StackId(key.Host, key.Repository, number);
        if (service is not GitHubForge github || PullRequestLinks.NativeStack(session, key) is not { } native)
            return ForgeFailure.Reject("stack_unknown");
        if (number != native.CountValue("number")) return ForgeFailure.Reject("stack_changed");
        var previous = StackOperations().FirstOrDefault(item => StackId.Parse(item) == stack)?["kind"];
        bool busy = previous.Field("type") switch
        {
            "merge_unconfirmed" => !previous!["content"].Yes("checked"),
            "rebase_ended" or null => false, _ => true
        };
        if (busy || rebasing.ContainsKey(stack) || !stackWriters.Add(stack)) return ForgeFailure.Reject("operation_running");
        try
        {
            var (outcome, plan) = await Task.Run(() => github.StartStackAsync(args, rebase), cancel);
            var numbers = new JsonArray(args["heads"].Rows().Select(row => row["number"]!.DeepClone()).ToArray());
            if (plan != null)
            {
                var state = stack.Operation(Wire.Tag("rebasing", new JsonObject { ["layers"] = plan.Progress() }));
                SaveStack(stack, state);
                var stop = CancellationTokenSource.CreateLinkedTokenSource(host.Stopping);
                rebasing[stack] = stop;
                Track(RebaseAsync(stack, key, numbers, state, plan, stop));
            }
            else if (outcome.Field("type") == "pending")
            {
                var state = stack.Operation(Wire.Tag("merging", new JsonObject
                {
                    ["id"] = outcome["content"].Field("id"), ["target"] = key.Number,
                    ["layers"] = numbers, ["adopted"] = outcome["content"].Yes("adopted")
                }));
                SaveStack(stack, state);
                Track(FollowMergeAsync(state, host.Stopping));
            }
            else if (outcome.Field("type") != "rejected") RefreshLayers(stack, numbers);
            return outcome;
        }
        finally { stackWriters.Remove(stack); }
    }

    private JsonObject StopRebase(HostCall call)
    {
        var (session, key, _) = Linked(call);
        PullRequestLinks.Writable(session);
        var stack = new StackId(key.Host, key.Repository, call.Args.CountValue("stack") ?? 0);
        if (stack.Shown(session) != null && rebasing.TryGetValue(stack, out var stop)) stop.Cancel();
        return Wire.Unit();
    }

    private async Task RebaseAsync(StackId stack, PullKey key, JsonArray numbers, JsonObject state, StackRebase plan,
        CancellationTokenSource stop)
    {
        var progress = state["kind"]!["content"]!["layers"]!.AsArray();
        try
        {
            await host.FlushAsync(host.Stopping);
            var outcome = await Task.Run(() => plan.RunAsync((index, status) => host.Post(() =>
            {
                progress[index]!["step"] = status;
                SaveStack(stack, state);
            }), stop.Token));
            state["kind"]!["type"] = "rebase_ended";
            SaveStack(stack, state);
            RefreshLayers(stack, numbers);
            ReportStack(stack, key, numbers, outcome);
        }
        catch (OperationCanceledException) when (host.Stopping.IsCancellationRequested) { }
        catch (Exception ex)
        {
            SaveStack(stack, null);
            Console.Error.WriteLine($"Stack rebase failed: {ex.Message}");
            ReportStack(stack, key, numbers, ForgeFailure.Reject("failed"));
        }
        finally
        {
            rebasing.Remove(stack);
            stop.Dispose();
        }
    }

    private async Task FollowMergeAsync(JsonObject state, CancellationToken cancel)
    {
        var stack = StackId.Parse(state);
        var started = state.CountValue("started_at") ?? Wire.Now / 1000;
        var operation = state["kind"]!["content"]!.AsObject();
        var id = operation.Required("id");
        var key = stack.Key((ulong)operation.CountValue("target")!.Value);
        var layers = operation["layers"]!.AsArray();
        JsonObject? outcome = null;
        long wait = 1;
        while (true)
        {
            long remaining = started + 300 - Wire.Now / 1000;
            if (remaining > 0) await Task.Delay(TimeSpan.FromSeconds(Math.Min(remaining, wait)), cancel);
            cancel.ThrowIfCancellationRequested();
            if (!StackOperations().Any(op => StackId.Parse(op) == stack && op["kind"]?["content"].Field("id") == id)) return;
            try
            {
                if (await OpenPullAsync(key, cancel) is GitHubForge service)
                {
                    var result = await service.PollMergeAsync(id);
                    if (result.Field("type") is not ("pending" or "uncertain")) { outcome = result; break; }
                }
            }
            catch (ForgeFailure failure) { if (failure.RetryAt is { } until) wait = Math.Max(1, until - Wire.Now / 1000); }
            catch (Exception ex) when (ex is ProtocolException or IOException or UnauthorizedAccessException)
            {
                Console.Error.WriteLine($"Could not check stack merge for {key}: {ex.Message}");
            }
            if (Wire.Now / 1000 >= started + 300) break;
            wait = Math.Min(wait * 2, 10);
        }
        if (outcome == null)
        {
            outcome = Wire.Tag("merge_unconfirmed", new JsonObject { ["id"] = id });
            operation.Remove("adopted");
            operation["checked"] = false;
            state["kind"]!["type"] = "merge_unconfirmed";
            SaveStack(stack, state);
        }
        else SaveStack(stack, null);
        RefreshLayers(stack, layers);
        ReportStack(stack, key, layers, outcome);
    }

    private void ResumeStacks()
    {
        foreach (var row in StackOperations())
        {
            var stack = StackId.Parse(row);
            var operation = row["kind"];
            if (operation.Field("type") == "merging")
                Track(FollowMergeAsync(row.DeepClone().AsObject(), host.Stopping));
            else if (operation.Field("type") == "rebasing")
            {
                SaveStack(stack, null);
                foreach (var layer in operation!["content"]?["layers"].Rows() ?? [])
                    if (ulong.TryParse(layer.Field("number"), out var number)) RequestPull(stack.Key(number));
            }
        }
    }

    internal void ReconcileStacks(PullKey? key = null, string? state = null)
    {
        foreach (var row in StackOperations())
        {
            var stack = StackId.Parse(row);
            var type = row["kind"].Field("type");
            if (type == "rebase_ended" && key == null) { SaveStack(stack, null); continue; }
            if (type != "merge_unconfirmed") continue;
            if (Wire.Now / 1000 - row.CountValue("started_at") >= 86400) { SaveStack(stack, null); continue; }
            var operation = row["kind"]!["content"]!.AsObject();
            if (key == null || key != stack.Key((ulong)operation.CountValue("target")!.Value)) continue;
            if (state is "merged" or "closed")
            {
                SaveStack(stack, null);
                if (state == "merged") ReportStack(stack, key, operation["layers"]!.AsArray(), Wire.Tag("applied"), true);
            }
            else if (state == "open" && !operation.Yes("checked"))
            {
                operation["checked"] = true;
                SaveStack(stack, row);
            }
        }
    }
}
