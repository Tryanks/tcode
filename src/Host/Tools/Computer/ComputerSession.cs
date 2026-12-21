using System.Diagnostics;
using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host.Computer;

internal sealed class ComputerSession
{
    private static readonly SemaphoreSlim[] Lanes = Enumerable.Range(0, 64).Select(_ => new SemaphoreSlim(1)).ToArray();
    private readonly ObservationCache states = new();
    private readonly Dictionary<(int, nint), string> roots = [];
    private long next;
    private ScreenPoint? pointer;

    private McpReply TextReply(string? id, string value) => McpReply.TextResult(states.Bound(id, value));

    public McpReply Run(string tool, JsonObject args, ComputerSettings config, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        if (tool == "read_text") return McpReply.TextResult(states.Page(args));
        if (tool is "search_ui" or "expand_ui" or "inspect_ui")
        {
            var state = states.Get(args.Required("state_id"));
            return TextReply(state.Id, tool switch
            {
                "search_ui" => state.Search(Text(args["text"]), Text(args["role"])),
                "expand_ui" => $"state_id: {state.Id}\n" + state.Tree.Expanded(args.Required("ref"),
                    (int)Math.Clamp(Number(args["depth"], 3), 0, UiNode.MaxDepth)),
                _ => state.Tree.Element(args.Required("ref")).Inspect(state.Id).ToJsonString()
            });
        }
        string? mode = Text(args["mode"]);
        var permissions = config.Permissions(mode, tool == "observe_ui");
        var surface = ComputerTools.Platform();
        if (tool is "find_roots" or "observe_ui")
        {
            var windows = Discover(surface, cancel);
            if (tool == "find_roots")
            {
                var matches = windows.Where(root => root.Matches(args)).Select(root => root.ToString()).ToArray();
                return TextReply(null, $"roots: {matches.Length} (platform-native order)\n" + string.Join('\n', matches));
            }
            var id = Text(args["root"]);
            var root = windows.FirstOrDefault(r => id == null || r.Ref == id) ??
                throw new ProtocolException("unknown_root", "The requested window is not available. Call find_roots again.");
            return Locked(root, cancel, () =>
            {
                var node = mode == "visual" ? new UiNode(root.Kind, root.Frame) { Title = root.Title } : surface.Observe(root, cancel);
                var tree = new AccessibilityTree(node, states.Previous(root));
                var capture = permissions.Always || permissions.Sparse && tree.TextSparse ? surface.Capture(root) : null;
                var saved = states.Save(root, tree);
                var reply = TextReply(saved.Id, saved.Render(permissions.Warning));
                if (capture != null)
                    reply.Content.Add(McpReply.Image(Convert.ToBase64String(capture), OperatingSystem.IsMacOS() ? "image/jpeg" : "image/png"));
                return reply;
            });
        }
        bool act = tool == "act_ui";
        if (act && !config.Input) throw new ProtocolException("permission_denied",
            "Observe-only mode is enabled in Settings → Computer Use. Input actions are disabled.");
        var previous = states.Get(args.Required("state_id"));
        return Locked(previous.Window, cancel, () => Execute(surface, config, previous, act, args, cancel));
    }

    private WindowRoot[] Discover(IDesktopSurface surface, CancellationToken cancel)
    {
        var live = surface.Windows(cancel).Where(w => w.Pid != Environment.ProcessId).ToArray();
        var keys = live.Select(w => w.Identity).ToHashSet();
        foreach (var key in roots.Keys.Where(key => !keys.Contains(key)).ToArray()) roots.Remove(key);
        for (int i = 0; i < live.Length; i++)
        {
            var window = live[i];
            if (!roots.TryGetValue(window.Identity, out var id)) roots[window.Identity] = id = $"@r{++next}";
            live[i] = window with { Ref = id };
        }
        return live;
    }

    private static McpReply Locked(WindowRoot root, CancellationToken cancel, Func<McpReply> work)
    {
        var lane = Lanes[root.Pid % Lanes.Length];
        lane.Wait(cancel);
        try { return work(); }
        finally { lane.Release(); }
    }

    private McpReply Execute(IDesktopSurface surface, ComputerSettings config, DesktopObservation previous, bool act,
        JsonObject args, CancellationToken cancel)
    {
        var condition = act ? args["expect"] as JsonObject : args;
        if (Text(condition?["ref"]) is string id) previous.Tree.Element(id);
        if (Text(condition?["scope_ref"]) is string parent) previous.Tree.Element(parent);
        var steps = new JsonArray();
        var descriptions = new List<string>();
        int? stopped = null;
        string activation = "none";
        if (act)
        {
            foreach (var action in Objects(args["actions"]))
            {
                cancel.ThrowIfCancellationRequested();
                string name = action.Required("action"), summary = name;
                ActionResult result;
                try
                {
                    var input = DesktopInput.Parse(previous, action);
                    summary = input.Summary;
                    if (config.Cursor && input.Point is { } point)
                    {
                        surface.Feedback(previous.Window, pointer, point, Flag(args["immediate"]), cancel);
                        pointer = point;
                    }
                    cancel.ThrowIfCancellationRequested();
                    result = surface.Perform(previous.Window, input, cancel);
                }
                catch (Exception e) when (e is not OperationCanceledException) { result = ActionResult.Failed(e.Message); }
                descriptions.Add(summary);
                if (result.Delivery is "background_pid" or "window_message") activation = "background";
                steps.Add(new JsonObject
                {
                    ["index"] = steps.Count + 1, ["action"] = name, ["outcome"] = result.Outcome,
                    ["message"] = result.Message, ["delivery"] = result.Delivery
                });
                if (result.Outcome == "didnt") { stopped = steps.Count; break; }
            }
        }

        string? immediate = condition == null ? "not_requested" : act && previous.Tree.Matches(condition) ? "preexisting" : null;
        long timeout = stopped == null ? Number(condition?["timeout_ms"], 3000) : 0;
        long started = Stopwatch.GetTimestamp();
        int polls = 0;
        DesktopObservation successor;
        string status;
        try
        {
            while (true)
            {
                cancel.ThrowIfCancellationRequested();
                polls++;
                var window = Discover(surface, cancel).FirstOrDefault(w => w.Identity == previous.Window.Identity &&
                    w.Ref == previous.Window.Ref) ?? throw DesktopInput.Stale();
                var tree = new AccessibilityTree(surface.Observe(window, cancel), previous.Tree);
                if (immediate != null) status = immediate;
                else if (tree.Matches(condition!)) status = "verified";
                else if (Stopwatch.GetElapsedTime(started).TotalMilliseconds >= timeout) status = "failed";
                else { cancel.WaitHandle.WaitOne(100); continue; }
                successor = states.Save(window, tree, descriptions);
                break;
            }
        }
        catch (Exception e) when (act && e is not OperationCanceledException)
        {
            return McpReply.TextResult(new JsonObject
            {
                ["previous_state_id"] = previous.Id, ["steps"] = steps, ["stopped_at"] = stopped, ["successor_error"] = e.Message
            }.ToJsonString(), true);
        }
        var report = new JsonObject { ["state_id"] = successor.Id, ["previous_state_id"] = previous.Id };
        if (!act)
        {
            report["status"] = status == "verified" ? "matched" : "timeout";
            report["until"] = Text(args["until"]) ?? "present";
            report["polls"] = polls;
            return TextReply(successor.Id, report.ToJsonString() + "\n" + successor.Tree.Folded());
        }
        var diff = successor.Tree.Diff(previous.Tree);
        report["outcome"] = stopped != null || status == "failed" ? "didnt" : status == "verified" ? "worked" :
            steps.Any(step => Text(step?["outcome"]) == "unknown") ? "unknown" : "worked";
        report["activation"] = activation;
        report["stopped_at"] = stopped;
        report["steps"] = steps;
        report["expect"] = status;
        report["diff_confidence"] = diff.Confidence;
        return TextReply(successor.Id, report.ToJsonString() + "\n" + diff.Text + "\n\n" + successor.Summary);
    }
}
