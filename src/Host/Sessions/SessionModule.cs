using System.Globalization;
using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule : IHostModule, ISessionDriver, IAsyncDisposable
{
    private HostRuntime host = null!;
    private readonly Dictionary<string, Resident> sessions = new(StringComparer.Ordinal);
    private readonly Dictionary<string, HashSet<Resident>> children = [];
    private readonly LinkedList<SessionState> deletedDrafts = [];
    private readonly Dictionary<string, CancellationTokenSource> titles = [];
    private readonly Dictionary<long, Task> operations = [];
    private long operationId;
    private readonly Dictionary<string, long> limits = [];
    private readonly HashSet<string> movingProjects = [];
    private readonly HashSet<string> deleting = [];
    private readonly Dictionary<string, JsonObject> capabilities = [];
    private long archivedRevision;
    private CancellationTokenSource? timer;
    private long timerDue;
    private bool started;
    private bool stopping;

    private sealed class Resident(SessionState state)
    {
        internal readonly SessionState State = state;
        internal string? ParentId;
        internal string? PreviousCwd;
        internal string? PreviousBranch;
        internal JsonArray? PreviousCheckouts;
        internal bool MirrorReported;
        internal long? Deadline;
        internal readonly SessionTimeline History = new() { Superseded = state.Records.Compact };
        internal JsonObject Meta => State.Meta;
        internal JsonObject Status => State.Status;
        internal JsonObject Extras => State.Extras;
        internal string Id => State.Id;
        internal string Provider => Meta.Required("provider");
        internal bool Draft => Meta["draft_text"] != null;
        internal bool Mirror => Meta["native_subagent"] != null;
        internal bool Child => Meta["parent_session_id"] != null && !Mirror || Meta["remote_parent"] != null;
        internal JsonArray Queue => ArrayAt(Extras, "queue");
        internal JsonObject Steers => ObjectAt(Extras, "pending_steers");
        internal bool Held
        {
            get => Flag(Extras["queue_held"]);
            set { if (value) Extras["queue_held"] = true; else Extras.Remove("queue_held"); }
        }
        internal bool StartFailed
        {
            get => Flag(Extras["queue_stranded"]);
            set { if (value && Queue.Count != 0) Extras["queue_stranded"] = true; else Extras.Remove("queue_stranded"); }
        }
        internal readonly SemaphoreSlim Admission = new(1, 1);
        internal long? LastMessage, LastHuman, LastStart, LastEnd;
        internal long? ActivityTime => new[] { LastMessage, LastStart, LastEnd }.Max();
        internal string? Outcome;
        internal long Generation;
        internal IProviderSession? Process;
        internal CancellationTokenSource? Lifetime;
        internal ProviderLaunch? Binding { get => State.ActiveLaunch; set => State.ActiveLaunch = value; }
        internal bool SwitchingHarness => Binding is { } live && (live.Provider != Provider ||
            live.ProfileId != (string?)Meta["profile_id"] || live.AcpAgentId != (string?)Meta["acp_agent_id"]);
        internal Task? Launch;
        internal Task? Retiring;
        internal string? BoundSpace;
        internal readonly Queue<AgentEvent> StartupEvents = new();
        internal JsonObject? Delivery;
        internal JsonObject? Applying;
        internal JsonArray? Confirmed;
        internal JsonObject? Refused;
        internal string? LaunchedBrief;
        internal bool ModelKnown;
        internal string? ConfirmedModel;
        internal JsonArray? Options;
        internal int TaskCount;
        internal JsonArray TaskList = [];
        internal HashSet<string> ListedTasks = [];
        internal Dictionary<string, long> TaskStops = [];
        internal long? StoppingSince;
        internal CancellationTokenSource? Preparation;
        internal Task? CreatingWorktree;
        internal bool Preparing => Preparation != null;
        internal bool Turn, Pumping, ResumePump, DispatchBlocked;
        internal bool HasWork => Turn || History.Running || Delivery != null || Preparing || Launch != null
            || PendingRewind != null || Applying != null || Steers.Count > 0;
        internal bool Busy => HasWork || TaskCount > 0 || History.PendingApprovals.Count != 0
            || History.PendingInput is { } input && (string?)input["delivery"] != "async"
            || Queue.OfType<JsonObject>().Any(q => (string?)q["origin"] == "human");
        internal bool SettleBlocked => Busy || Queue.Count != 0;
        internal long? IdleUntil;
        internal JsonObject? PendingRewind;
        internal bool SwitchingForRewind;
        internal Dictionary<(string Checkpoint, string Mode), TaskCompletionSource<JsonObject>> Previews = [];
        internal Dictionary<string, JsonObject> DecisionAuthors = [];
        internal HashSet<string> Resolving = [];
        internal long? SettleDue;

        internal void Apply(JsonObject record)
        {
            var e = History.ApplyRecord(record);
            if (Int(record["ts"]) is not { } ts) return;
            switch ((string?)e["type"])
            {
                case "item_completed" when ((string?)e["content"]?["kind"] == "user_message"):
                case "steer_requested":
                    LastMessage = Math.Max(ts, LastMessage ?? 0);
                    if ((record["origin"]?.ToString() ?? (Child ? "agent" : "human")) == "human")
                        LastHuman = Math.Max(ts, LastHuman ?? 0);
                    break;
                case "turn_started":
                    LastStart = Math.Max(ts, LastStart ?? 0);
                    Outcome = null;
                    break;
                case "turn_completed":
                case "provider_start_failed":
                    LastEnd = Math.Max(ts, LastEnd ?? 0);
                    Outcome = (string?)e["status"] ?? "failed";
                    break;
            }
        }
    }

    private static long Seconds => Wire.Now / 1000;
    private static string Id() => Guid.NewGuid().ToString();
    private static bool Flag(JsonNode? node) => node is JsonValue v && v.TryGetValue<bool>(out var b) && b;
    private static long? Int(JsonNode? node)
        => long.TryParse(node?.ToString(), NumberStyles.Integer, CultureInfo.InvariantCulture, out var n) ? n : null;
    private static long RequiredInt(JsonObject data, string key)
        => Int(data[key]) ?? throw new ProtocolException("decode_error", $"Missing or invalid {key}.");
    private static JsonObject Copy(JsonObject value) => (JsonObject)value.DeepClone();
    private static JsonArray ArrayAt(JsonObject data, string key)
        => (data[key] ??= new JsonArray()).AsArray();
    private static JsonObject ObjectAt(JsonObject data, string key)
        => (data[key] ??= new JsonObject()).AsObject();
    private static IEnumerable<JsonObject> Rows(JsonNode? node)
        => node is JsonArray array ? array.OfType<JsonObject>() : [];
    private static JsonArray CloneRows(IEnumerable<JsonObject> rows)
        => new([.. rows.Select(row => row.DeepClone())]);
    private static JsonArray Strings(IEnumerable<string> values)
        => new([.. values.Select(v => (JsonNode?)v)]);
    private static bool Has(JsonNode? array, string value)
        => array is JsonArray a && a.Any(n => (string?)n == value);
    private static void Put(JsonObject data, string key, JsonNode? value)
    {
        if (value == null) data.Remove(key);
        else data[key] = value.DeepClone();
    }

    private JsonObject Caps(string provider)
    {
        if (!capabilities.TryGetValue(provider, out var caps))
            capabilities[provider] = caps = ProviderCapabilities.For(provider);
        return caps;
    }

    private bool Alive(Resident r) => !stopping && sessions.GetValueOrDefault(r.Id) == r
        && host.Sessions.GetValueOrDefault(r.Id) == r.State && !deleting.Contains(r.Id);
    private bool InTransit(Resident r) => host.Remote?.MovingThread(r.Id) == true;
    private bool MovingProject(string id) => movingProjects.Contains(id) || host.Remote?.MovingProject(id) == true;
    private static ProtocolException Moving() => new("project_busy", "This project is being moved.");
    private static bool Settled(JsonObject meta) => (string?)meta["settled_override"] == "settled"
        || meta["settled_override"] == null && meta["settled_at"] != null;
    private static bool Archived(Resident r) => r.Meta["archived_at"] != null;
    private Resident ResidentFor(SessionState session)
    {
        if (!sessions.TryGetValue(session.Id, out var r) || r.State != session) Restore(session);
        return sessions[session.Id];
    }
    private Resident Thread(string id)
    {
        if (deleting.Contains(id) || !host.Sessions.TryGetValue(id, out var session))
            throw new ProtocolException("unknown_session", "This thread is no longer available on the host.");
        return ResidentFor(session);
    }
    private Resident Writable(HostCall call, bool allowMirror = false)
    {
        var r = Thread(call.SessionId);
        if (Archived(r)) throw new ProtocolException("archived_session", "Unarchive this thread first.");
        if (!allowMirror && r.Mirror) throw new ProtocolException("read_only_session", "Native subagent conversations are read-only.");
        if (InTransit(r) || r.State.ProjectId is { } id && movingProjects.Contains(id)) throw Moving();
        if (!Visible(r, call.Peer)) throw new ProtocolException("out_of_scope", "This thread is outside the shared space.");
        return r;
    }

    public void Register(HostRuntime runtime)
    {
        host = runtime;
        runtime.SessionsDriver = this;
        runtime.Started += Started;
        runtime.Appended += Appended;
        runtime.SettingsChanged += SettingsChanged;
        runtime.Subscribed += Subscribed;
        runtime.Unsubscribed += Unsubscribed;
        RegisterProjects();
        RegisterManagement();
        RegisterProjections();
        RegisterTurns();
        RegisterBranches();
        RegisterSelection();
        RegisterCollaboration();
    }

    public void Restore(SessionState session)
    {
        if (sessions.TryGetValue(session.Id, out var existing) && existing.Process != null)
            throw new ProtocolException("thread_busy", "Stop the running provider before restoring this thread.");
        if (existing != null) Detach(existing);
        var r = new Resident(session);
        sessions[session.Id] = r;
        Reparent(r, (string?)r.Meta["parent_session_id"]);
        for (int i = 0; i < session.Records.Count; i++) r.Apply(session.Records[i]);
        if (session.Records.Compacted.Count > 0) host.Changed();
        if (r.Meta["settled_override"] == null && r.Meta["settled_at"] != null)
            r.Meta["settled_override"] = "settled";
        if (r.Meta["pending_fork"] is JsonValue fork && fork.TryGetValue<bool>(out var whole))
            Put(r.Meta, "pending_fork", whole ? "tail" : null);
        SeedAcp(r);
        Initialise(r);
        ObserveWorkspace(r);
        if (started)
        {
            Repair(r);
            Refresh(session);
        }
    }

    public SessionTimeline Timeline(SessionState session) => ResidentFor(session).History;

    public void Forget(SessionState session)
    {
        if (!sessions.TryGetValue(session.Id, out var r) || r.State != session) return;
        if (host.Sessions.GetValueOrDefault(r.Id) == session || r.Process != null || r.Preparing)
            throw Busy();
        CancelTitle(r.Id);
        if (Archived(r) || AffectsArchive(r)) ArchiveChanged([r]);
        Detach(r);
        ArmTimer();
    }

    private void Started()
    {
        started = true;
        archivedRevision = Int(host.Extras["archived_revision"]) ?? 0;
        LoadTemplates();
        foreach (var r in sessions.Values.ToArray()) Repair(r);
        foreach (var r in sessions.Values.ToArray())
        {
            if (!Alive(r)) continue;
            ProjectStatus(r);
            if (Archived(r)) continue;
            CheckSettlement(r);
            if (r.Child) RecoverReport(r);
            if (r.Queue.Count > 0) Wake(r);
        }
        ArmTimer();
    }

    private void Repair(Resident r)
    {
        var current = r.History.Current;
        var identity = current?.ProviderId ?? (string?)r.Meta["native_subagent"];
        if (current is { Status: null } && (current.Running || identity != null))
            host.Append(r.State, new(AgentKind.TurnCompleted, new()
            {
                ["turn_id"] = identity ?? "", ["status"] = "interrupted", ["usage"] = null
            }), timestamp: Int(r.State.Records.LastOrDefault()?["ts"]));
        foreach (var entry in r.History.Entries.Where(x => x.Background && (string?)x.Content["status"] == "in_progress").ToArray())
        {
            var item = Copy(entry.Event);
            item["content"]!["status"] = "interrupted";
            host.Append(r.State, new(AgentKind.ItemCompleted, item));
        }
        r.History.MarkIdle();
        ClearWithdrawnWakes(r);
        if (r.Steers.Count != 0) RequeueSteers(r);
        r.Extras.Remove("turn_space");
        r.Extras.Remove("callback_questions");
        r.Status["terminal_contexts"] = new JsonArray();
        r.Status["terminals"] = new JsonArray();
        r.Status["terminal_splits"] = new JsonArray();
        r.Status["active_terminal_id"] = null;
    }

    private void Appended(SessionState session, AgentEvent message)
    {
        var r = ResidentFor(session);
        int entries = r.History.Entries.Count;
        for (int i = r.History.Count; i < session.Records.Count; i++) r.Apply(session.Records[i]);
        bool startsMessage = message.Kind == AgentKind.SteerRequested || message.Kind == AgentKind.ItemCompleted &&
            (string?)message.Fields["content"]?["kind"] == "user_message";
        if ((startsMessage || message.Kind == AgentKind.RewindUndoClosed) && r.Meta["fork_origin"] is JsonObject origin &&
            (string?)origin["branch"] is { } branch && r.History.Entries.Any(e => e.UndoToken == null && e.Branch == branch))
            origin.Remove("branch");
        if (startsMessage || message.Kind is AgentKind.TurnStarted or AgentKind.TurnCompleted or AgentKind.ProviderStartFailed)
            r.Meta["updated_at"] = Math.Max(Int(r.Meta["updated_at"]) ?? 0, Int(session.Records[^1]["ts"]) / 1000 ?? Seconds);
        if (message.Kind == AgentKind.PlanUpdated)
        {
            ProjectPlan(r);
            host.Invalidate("session_plan", r.Id);
        }
        if (message.Kind is not AgentKind.Delta || entries != r.History.Entries.Count) Signal(r);
    }

    private void SettingsChanged()
    {
        foreach (var r in sessions.Values.ToArray())
        {
            if (!Alive(r) || Archived(r)) continue;
            CheckSettlement(r);
            ProjectStatus(r);
            host.Invalidate("session_status", r.Id);
        }
        InvalidateIndex();
        ArmTimer();
    }

    private void Signal(Resident r)
    {
        if (!Alive(r)) return;
        ObserveWorkspace(r);
        var seen = new HashSet<string>();
        for (Resident? current = r; current != null && seen.Add(current.Id); current = Parent(current))
        {
            ProjectStatus(current);
            host.Tools?.RefreshWatches(current.State);
            host.Invalidate("session_status", current.Id);
            if (current.Meta["remote_parent"] != null) host.Remote?.RemoteChildChanged(current.State);
        }
        InvalidateIndex(seen);
        SetIdleDeadline(r);
        host.Changed();
    }

    public void Refresh(SessionState session)
    {
        if (host.Sessions.GetValueOrDefault(session.Id) != session) return;
        var r = ResidentFor(session);
        if (!Alive(r)) return;
        if (r.Process == null && r.Launch == null && (r.Draft || r.Provider == "acp" && r.Meta["model"] == null))
        {
            SeedAcp(r);
            SeedCommands(session);
        }
        Signal(r);
        CheckSettlement(r);
        ArmTimer();
    }

    public void RefreshPolicy()
    {
        InvalidateIndex();
        foreach (var r in sessions.Values.ToArray())
        {
            if (!Alive(r)) continue;
            if (InTransit(r))
            {
                Reschedule(r);
                continue;
            }
            if (r.Child) RecoverReport(r);
            foreach (var request in r.History.PendingApprovals.ToArray()) DeclineReviewed(r, request);
            if (r.Extras["turn_space"] != null && !Allowed(r, (string?)r.Extras["turn_space"]) && r.HasWork)
                Track(r, InterruptAsync(r, false));
            Signal(r);
            CheckSettlement(r);
            if (r.Queue.Count > 0) Wake(r);
        }
    }

    private Resident? Parent(Resident r) => (string?)r.Meta["parent_session_id"] is { } id && id != r.Id
        && sessions.TryGetValue(id, out var parent) && Alive(parent) ? parent : null;
    private IEnumerable<Resident> All() => sessions.Values.Where(Alive);
    private void Reparent(Resident r, string? parent)
    {
        if (r.ParentId == parent) return;
        if (r.ParentId != null && children.TryGetValue(r.ParentId, out var old))
        {
            old.Remove(r);
            if (old.Count == 0) children.Remove(r.ParentId);
        }
        r.ParentId = parent;
        if (parent == null || parent == r.Id) return;
        if (!children.TryGetValue(parent, out var rows)) children[parent] = rows = [];
        rows.Add(r);
    }

    private void Detach(Resident r)
    {
        Reparent(r, null);
        sessions.Remove(r.Id);
        if (r.Deadline is { } at) deadlines.Remove((at, r.Id));
        foreach (var key in streams.Where(item => item.Key.Thread == r.Id || item.Value == r).Select(item => item.Key).ToArray())
            streams.Remove(key);
    }

    private IEnumerable<Resident> Children(Resident r)
        => children.TryGetValue(r.Id, out var rows) ? rows.Where(Alive) : [];
    private IEnumerable<Resident> Family(Resident root)
    {
        var seen = new HashSet<string>();
        Queue<Resident> remaining = new();
        remaining.Enqueue(root);
        while (remaining.TryDequeue(out var current))
        {
            if (!seen.Add(current.Id)) continue;
            yield return current;
            foreach (var child in Children(current)) remaining.Enqueue(child);
        }
    }

    private void Track(Resident? r, Task operation)
    {
        if (operation.IsCompletedSuccessfully) return;
        long id = ++operationId;
        var completion = FinishTask(id, r, operation);
        if (!completion.IsCompleted) operations.Add(id, completion);
    }

    private async Task FinishTask(long id, Resident? r, Task operation)
    {
        try { await operation; }
        catch (OperationCanceledException) when (r == null || !Alive(r) || host.Stopping.IsCancellationRequested) { }
        catch (Exception e)
        {
            if (r == null || Alive(r)) host.Notify("error", Wire.Tag("external", e.Message), r?.Id);
        }
        finally { operations.Remove(id); }
    }

    public async ValueTask DisposeAsync()
    {
        stopping = true;
        if (timer is { IsCancellationRequested: false }) timer.Cancel();
        host.Started -= Started;
        host.Appended -= Appended;
        host.SettingsChanged -= SettingsChanged;
        host.Subscribed -= Subscribed;
        host.Unsubscribed -= Unsubscribed;
        foreach (var job in titles.Values.ToArray()) job.Cancel();
        foreach (var r in sessions.Values.ToArray()) await StopAsync(r.State, CancellationToken.None);
        while (operations.Count != 0) await Task.WhenAll(operations.Values.ToArray());
    }
}
