using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed partial class ControlTools : IAsyncDisposable
{
    private const int LogLimit = 200;
    private const int Budget = 32 * 1024;
    private readonly HostRuntime host;
    private readonly TerminalWorkspaces terminals;
    private readonly Dictionary<Request, Task<JsonObject>> receipts = [];
    private readonly Queue<Request> completed = [];

    private readonly record struct Request(string? Machine, string? Space, string Caller, string Tool, string Key);

    private sealed record Origin(SessionState Actor, HostPeer Source)
    {
        public string Id => Actor.Id;
        public string? Machine => Source.MachineId;
        public bool Remote => Machine is not null;
        public bool Owns(SessionState target) => Remote
            ? Text(target.Meta["remote_parent"]?["machine"]) == Machine &&
                Text(target.Meta["remote_parent"]?["thread_id"]) == Id
            : Text(target.Meta["parent_session_id"]) == Id && target.Meta["native_subagent"] is null;
    }

    public ControlTools(HostRuntime host, TerminalWorkspaces terminals)
    {
        this.host = host;
        this.terminals = terminals;
        host.Query("control_activity", Activity);
        host.Command("stop_watching_threads", StopWatching);
        host.Appended += Observe;
    }

    private ISessionDriver Driver => host.SessionsDriver ??
        throw new ProtocolException("unavailable", "The session runtime is not available.");

    private static ProtocolException Refused(string message) => new("refused", message);
    private static ProtocolException Invalid(string message) => new("invalid_argument", message);
    private static string Title(SessionState session) => Text(session.Meta["title"]) ?? "";

    private static JsonObject Copy(JsonObject obj) => (JsonObject)obj.DeepClone();

    private static void Optional(JsonObject obj, string key, JsonNode? value)
    {
        if (value is not null) obj[key] = value.Parent is null ? value : value.DeepClone();
    }

    private static JsonArray ArrayAt(JsonObject obj, string key)
    {
        if (obj[key] is JsonArray array) return array;
        var fresh = new JsonArray();
        obj[key] = fresh;
        return fresh;
    }

    private HostPeer Peer(Origin origin)
    {
        if (!Flag(host.Settings["control"]?["enabled"], true))
            throw Refused("tcode_control is turned off in Settings → Control.");
        if (origin.Remote)
        {
            if (!Flag(host.Settings["control"]?["machines"], true) || host.Remote?.HasMachineLink != true)
                throw Refused("This host is not accepting grouped-machine operations.");
            return HostPeer.Local;
        }
        if (!host.Sessions.TryGetValue(origin.Id, out var current) || current != origin.Actor)
            throw Refused("Unknown thread.");
        RequireStationary(current);
        if (current.Meta["archived_at"] is not null) throw Refused("This thread is archived.");
        var peer = host.CallerPeer(current);
        if (peer.SpaceId != origin.Source.SpaceId) throw Refused("The thread's space changed during the operation.");
        return peer;
    }

    private static bool Open(Origin origin, SessionState target)
        => !Flag(target.Status["draft"]) && target.Meta["draft_text"] == null &&
            origin.Source.AllowsProject(target.ProjectId) &&
            (!origin.Remote || Text(target.Meta["started_by"]?["machine"]) == origin.Machine);

    private SessionState Target(Origin origin, string id)
    {
        var peer = Peer(origin);
        if (!host.Sessions.TryGetValue(id, out var target) || Flag(target.Status["draft"]) ||
            target.Meta["draft_text"] != null || origin.Remote && !Open(origin, target))
            throw new ProtocolException("unknown_thread", $"Unknown thread: {id}.");
        if (!peer.AllowsProject(target.ProjectId)) throw new ProtocolException("outside_space", "Thread outside this space.");
        return target;
    }

    private void RequireStationary(SessionState target)
    {
        if (host.Remote?.MovingThread(target.Id) == true) throw Refused("This thread is moving to another machine.");
    }

    private SessionState Writable(Origin origin, string id)
    {
        var thread = Target(origin, id);
        RequireStationary(thread);
        if (thread.Meta["archived_at"] is not null) throw Refused("Unarchive this thread first.");
        if (thread.Meta["native_subagent"] is not null) throw Refused("A native subagent mirror is read-only.");
        if (Flag(thread.Status["draft"])) throw Refused("An unsent draft belongs to its composer.");
        return thread;
    }

    private bool InScope(Origin origin, string? id) => id != null &&
        host.Sessions.TryGetValue(id, out var target) && Open(origin, target);

    private static bool Covers(Origin origin, JsonNode? scope, string? project)
        => origin.Source.AllowsProject(project) && (scope is JsonObject projects
            ? project is not null && Strings(projects["projects"]).Contains(project)
            : Text(scope) == "host" || project == origin.Actor.ProjectId);

    private IEnumerable<SessionState> Threads(Origin origin, JsonNode? scope)
        => host.Sessions.Values.Where(s => Open(origin, s) && Covers(origin, scope, s.ProjectId));

    private static bool RemoteGit(JsonObject args)
        => Variant(args["op"]).Name is "push" or "pull" or "commit_push" or "publish_branch";

    private static void CheckSpace(HostPeer peer, string tool, JsonObject args)
    {
        if (peer.SpaceId is null) return;
        if (args["machine"] is not null || tool is "list_machines" or "start_thread_on_machine")
            throw Refused("A shared thread cannot reach other machines.");
        switch (tool)
        {
            case "get_settings" or "patch_settings" or "set_model_guide" or "create_project" or "delete_threads":
                throw Refused($"{tool} is unavailable in this space.");
            case "terminal" or "read_terminal" when !Flag(peer.Policy?["terminals"]):
                throw Refused("This space does not allow terminals.");
            case "pull_request" or "get_pull_request" when !Flag(peer.Policy?["git_remote"]):
            case "git" when RemoteGit(args) && !Flag(peer.Policy?["git_remote"]):
                throw Refused("This space does not allow remote source control.");
            case "move_thread" or "start_thread" when Text(args["project_id"]) is string id && !peer.AllowsProject(id):
                throw Refused("Choose a project in this space.");
        }
    }

    private static void ResolveSelf(JsonObject args, string id)
    {
        if (Text(args["thread_id"]) == "self") args["thread_id"] = id;
        foreach (var change in Objects(args["changes"]))
            if (Text(change["thread_id"]) == "self") change["thread_id"] = id;
        if (args["thread_ids"] is JsonArray ids)
            for (int i = 0; i < ids.Count; i++)
                if (Text(ids[i]) == "self") ids[i] = id;
    }

    private async Task<JsonObject> InvokeCommand(Origin origin, string name, JsonObject args, CancellationToken cancel)
    {
        if (Text(args["session_id"]) is string id) Target(origin, id);
        return await host.InvokeAsync(Peer(origin), "command", name, args, cancel);
    }

    private async Task<JsonObject> Idempotent(Origin origin, string tool, string key, Func<Task<JsonObject>> execute,
        CancellationToken cancel)
    {
        var request = new Request(origin.Machine, origin.Source.SpaceId, origin.Id, tool, key);
        if (receipts.TryGetValue(request, out var prior)) return Copy(await prior.WaitAsync(cancel));
        var run = execute();
        receipts.Add(request, run);
        try
        {
            var answer = await run;
            completed.Enqueue(request);
            while (completed.Count > LogLimit) receipts.Remove(completed.Dequeue());
            return Copy(answer);
        }
        catch
        {
            receipts.Remove(request);
            throw;
        }
    }

    private static JsonObject Batch(string id, string outcome, string? reason = null, JsonArray? effects = null)
    {
        var item = new JsonObject { ["target"] = id, ["outcome"] = outcome };
        Optional(item, "reason", reason);
        Optional(item, "side_effects", effects);
        return item;
    }

    private static JsonObject Skipped(string id, ProtocolException error)
        => Batch(id, "skipped", error.Code is "outside_space" or "unknown_thread" ? error.Code : error.Message);

    private static JsonObject Results(JsonArray results) => new() { ["results"] = results };

    private JsonObject Activity(HostCall call)
    {
        if (!call.Peer.Full) throw new ProtocolException("out_of_scope", "The Control log requires full access.");
        var thread = Text(call.Args["filter"]?["thread_id"]);
        var action = Text(call.Args["filter"]?["action"]);
        var limit = (int)Math.Clamp(Number(call.Args["limit"], LogLimit), 0, LogLimit);
        var threads = new Dictionary<string, string>();
        var actions = new List<string>();
        var entries = new JsonArray();
        int total = 0;
        foreach (var record in Objects(host.Extras["control_activity"]))
        {
            if (record["action"] is not JsonObject detail || Text(detail["actor_thread_id"]) is not string actor ||
                Text(record["target_thread_id"]) is not string target || Text(detail["action"]) is not string name) continue;
            threads.TryAdd(target, Text(record["target_title"]) ?? "");
            threads.TryAdd(actor, Text(detail["actor_title"]) ?? "");
            if (!actions.Contains(name)) actions.Add(name);
            if (thread is not null && thread != actor && thread != target || action is not null && action != name) continue;
            if (total++ < limit) entries.Add(record.DeepClone());
        }
        return Wire.Tag("control_activity", new JsonObject
        {
            ["entries"] = entries, ["total"] = total, ["actions"] = TextList(actions),
            ["threads"] = List(threads.Select(item => new JsonObject { ["id"] = item.Key, ["title"] = item.Value }))
        });
    }

    public void RecordSelfSettlement(SessionState session, string quote)
        => Audit(new(session, HostPeer.Local), session, "settled_itself", quote);

    private void Audit(Origin origin, SessionState target, string action, string? detail = null)
    {
        var actor = origin.Actor;
        var entry = new JsonObject
        {
            ["actor_thread_id"] = actor.Id, ["actor_title"] = Title(actor), ["action"] = action
        };
        Optional(entry, "actor_machine", origin.Machine);
        Optional(entry, "detail", detail);
        if (host.Sessions.GetValueOrDefault(target.Id) == target)
            host.Append(target, new(AgentKind.ControlAction, entry));
        if (!origin.Remote && actor != target && host.Sessions.GetValueOrDefault(actor.Id) == actor)
        {
            var reflected = Copy(entry);
            reflected["detail"] = detail is not null ? $"{Title(target)} — {detail}" : Title(target);
            host.Append(actor, new(AgentKind.ControlAction, reflected));
        }
        var log = ArrayAt(host.Extras, "control_activity");
        log.Insert(0, new JsonObject
        {
            ["target_thread_id"] = target.Id, ["target_title"] = Title(target),
            ["at"] = Wire.Now, ["action"] = entry
        });
        while (log.Count > LogLimit) log.RemoveAt(log.Count - 1);
        host.Changed();
    }
}
