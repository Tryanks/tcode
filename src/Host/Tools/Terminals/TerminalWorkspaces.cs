using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed class TerminalWorkspaces : IAsyncDisposable
{
    private const int Limit = 6;
    private sealed record Split(long First, long Second, string Direction)
    {
        public bool Contains(long id) => First == id || Second == id;
    }

    private sealed class Tab(long id, SessionState session, LiveTerminal terminal, TerminalFrame frame)
    {
        public long Id => id;
        public SessionState Session => session;
        public LiveTerminal Terminal => terminal;
        public TerminalFrame Frame { get; set; } = frame;
    }

    private sealed record Pending(long Request, long? Target, string Kind, string? Direction);

    private sealed class Drawer
    {
        public readonly Dictionary<long, Tab> Tabs = [];
        public readonly List<Split> Splits = [];
        public readonly HashSet<Pending> Pending = [];
        public long? Active;
        public bool Open;
        public float Height = 240;
        public bool AtLimit => Tabs.Count + Pending.Count(p => p.Kind != "restart" || p.Target is null) >= Limit;

        public bool CanSplit(long id)
            => !AtLimit && Tabs.ContainsKey(id) && !Splits.Any(s => s.Contains(id)) &&
               !Pending.Any(p => p.Kind == "split" && p.Target == id);
    }

    private readonly HostRuntime host;
    private readonly Dictionary<string, Drawer> drawers = [];
    private readonly Dictionary<long, Tab> byId = [];
    private readonly HashSet<Task> jobs = [];

    public TerminalWorkspaces(HostRuntime host)
    {
        this.host = host;
        host.Command("terminal_input", Input);
        host.Command("clear_terminal", Clear);
        host.Command("resize_terminal", Resize);
        host.Command("set_terminal_height", Command);
        host.Command("toggle_terminal_panel", Command);
        host.Command("close_terminal_panel", Command);
        host.Command("restart_terminal", Command);
        host.Command("new_terminal", Command);
        host.Command("split_terminal", Command);
        host.Command("activate_terminal", Command);
        host.Command("close_terminal", Command);
        host.Command("capture_terminal_selection", Command);
        host.Command("remove_terminal_context", Command);
        host.Topic("terminal", c => Full(Find(c)));
        host.Unsubscribed += Unsubscribed;
        host.Authorizing += Authorize;
        host.Started += Restore;
    }

    private void Restore()
    {
        foreach (var session in host.Sessions.Values)
        {
            var contexts = session.Status["terminal_contexts"] as JsonArray;
            session.Status["terminals"] = new JsonArray();
            session.Status["terminal_splits"] = new JsonArray();
            session.Status["active_terminal_id"] = null;
            session.Status["terminal_open"] = false;
            session.Status["terminal_height"] = 240;
            session.Status["terminal_limit_reached"] = false;
            session.Status["terminal_split_available"] = false;
            if (contexts is null) session.Status["terminal_contexts"] = new JsonArray();
        }
    }

    private static ProtocolException Unknown() => new("unknown_terminal", "This terminal no longer exists.");

    public string? Owner(long id) => byId.GetValueOrDefault(id)?.Session.Id;

    public int OpenCount(string projectId, IReadOnlySet<string> sessionIds)
        => drawers.Where(entry => sessionIds.Contains(entry.Key) ||
                host.Sessions.TryGetValue(entry.Key, out var session) && session.ProjectId == projectId &&
                Flag(session.Status["draft"]))
            .Sum(entry => entry.Value.Tabs.Count +
                entry.Value.Pending.Count(p => p.Kind != "restart" || p.Target is null));

    public bool HasLive(string sessionId) => drawers.TryGetValue(sessionId, out var drawer)
        && (drawer.Pending.Count > 0 || drawer.Tabs.Values.Any(tab => !tab.Terminal.Exited));

    private static void CheckAccess(HostPeer peer, SessionState session)
    {
        if (peer.MachineId is not null || peer.SpaceId is not null &&
            (!peer.AllowsProject(session.ProjectId) || !Flag(peer.Policy?["terminals"])))
            throw new ProtocolException("out_of_scope", "This space does not allow this terminal.");
    }

    private void Authorize(HostCall call, string kind)
    {
        if (call.Type == "terminal" && kind == "subscribe") Find(call);
    }

    private Tab Find(HostCall call)
    {
        var id = Number(call.Args["terminal_id"]);
        if (!byId.TryGetValue(id, out var tab) || !host.Sessions.ContainsKey(tab.Session.Id)) throw Unknown();
        CheckAccess(call.Peer, tab.Session);
        if (Text(call.Args["session_id"]) is string sessionId && sessionId != tab.Session.Id) throw Unknown();
        return tab;
    }

    public JsonObject Read(long id, HostPeer peer)
    {
        if (!byId.TryGetValue(id, out var tab)) throw Unknown();
        CheckAccess(peer, tab.Session);
        var state = tab.Terminal.ReadScreen();
        return new JsonObject
        {
            ["thread_id"] = tab.Session.Id, ["terminal_id"] = id,
            ["title"] = Text(tab.Session.Meta["title"]) ?? "", ["text"] = state.Text,
            ["exited"] = state.Exited, ["exit_code"] = state.ExitCode
        };
    }

    private async Task<JsonObject> Input(HostCall call)
    {
        var tab = Find(call);
        byte[] bytes;
        try { bytes = Convert.FromBase64String(call.Args.Required("bytes")); }
        catch (FormatException) { throw new ProtocolException("decode_error", "Invalid terminal input encoding."); }
        await tab.Terminal.SendAsync(bytes, call.Cancel);
        return Wire.Unit();
    }

    private JsonObject Clear(HostCall call)
    {
        Find(call).Terminal.Clear();
        return Wire.Unit();
    }

    private JsonObject Resize(HostCall call)
    {
        var tab = Find(call);
        static int Dimension(JsonObject args, string key, int max = ushort.MaxValue) =>
            Math.Clamp(Integer(args, key, 0, ushort.MaxValue), 1, max);
        tab.Terminal.Resize(Dimension(call.Args, "cols", 1000), Dimension(call.Args, "rows", 1000),
            Dimension(call.Args, "cell_width"), Dimension(call.Args, "cell_height"));
        return Wire.Unit();
    }

    private JsonObject Command(HostCall call)
    {
        var session = host.Session(call.SessionId);
        CheckAccess(call.Peer, session);
        if (!drawers.TryGetValue(session.Id, out var drawer))
            drawers[session.Id] = drawer = new Drawer();
        var args = call.Args;
        var id = Number(args["terminal_id"]);
        var contexts = (session.Status["terminal_contexts"] ??= new JsonArray()).AsArray();
        switch (call.Type)
        {
            case "set_terminal_height":
                if (!float.TryParse(args["height"]?.ToString(), System.Globalization.CultureInfo.InvariantCulture,
                        out var height) || !float.IsFinite(height) || height <= 0)
                    throw new ProtocolException("invalid_argument", "Expected a positive terminal height.");
                drawer.Height = height;
                break;
            case "toggle_terminal_panel" when !drawer.Open:
                drawer.Open = true;
                if (drawer.Tabs.Count == 0 && drawer.Pending.Count == 0)
                    Start(session, drawer, "open", null, null);
                break;
            case "toggle_terminal_panel":
            case "close_terminal_panel":
                drawer.Open = false;
                drawer.Pending.Clear();
                break;
            case "new_terminal":
                Start(session, drawer, "new", drawer.Active, null);
                break;
            case "split_terminal":
                var direction = args.Required("direction");
                if (direction is not ("horizontal" or "vertical"))
                    throw new ProtocolException("invalid_argument", "Unknown split direction.");
                Start(session, drawer, "split", args["terminal_id"] is null ? drawer.Active : id, direction);
                break;
            case "restart_terminal":
                Start(session, drawer, "restart", args["terminal_id"] is null ? drawer.Active : id, null);
                break;
            case "activate_terminal":
                if (!drawer.Tabs.ContainsKey(id)) throw Unknown();
                drawer.Active = id;
                break;
            case "close_terminal":
                Close(drawer, id);
                break;
            case "capture_terminal_selection":
                if (!drawer.Tabs.TryGetValue(id, out var tab)) throw Unknown();
                if (args["selection"] is not JsonObject selected || Text(selected["text"]) is not { Length: > 0 } text)
                    throw new ProtocolException("no_selection", "Select terminal text first.");
                var first = Number(selected["line_start"], -1);
                var last = Number(selected["line_end"], -1);
                if (first < 0 || last < first)
                    throw new ProtocolException("invalid_argument", "Invalid terminal selection range.");
                var next = Objects(contexts).Select(item => Number(item["id"])).DefaultIfEmpty().Max() + 1;
                contexts.Add(new JsonObject
                {
                    ["id"] = Math.Max(next, host.NextOperationId()), ["terminal_label"] = tab.Frame.Title,
                    ["line_start"] = first, ["line_end"] = last, ["text"] = text
                });
                break;
            case "remove_terminal_context":
                var contextId = Number(args["context_id"]);
                var selection = Objects(contexts).FirstOrDefault(entry => Number(entry["id"]) == contextId);
                if (selection is null)
                    throw new ProtocolException("unknown_terminal_context", "This terminal selection is no longer available.");
                contexts.Remove(selection);
                break;
        }
        Refresh(session, drawer);
        return Wire.Unit();
    }

    private void Start(SessionState session, Drawer drawer, string kind, long? target, string? direction)
    {
        if (session.Meta["archived_at"] is not null)
            throw new ProtocolException("archived", "Restore this thread before opening a terminal.");
        if (target is long id && !drawer.Tabs.ContainsKey(id)) throw Unknown();
        if (kind != "restart" && drawer.AtLimit)
            throw new ProtocolException("terminal_limit", "This thread has reached its terminal limit.");
        if (kind == "split" && (target is not long first || !drawer.CanSplit(first)))
            throw new ProtocolException("terminal_split_unavailable", "There is no terminal available to split.");
        if (kind == "restart") drawer.Pending.RemoveWhere(p => p.Kind == "restart" && p.Target == target);
        string? inherited = kind is "new" or "split" && target is long selected
            ? drawer.Tabs[selected].Terminal.Directory : null;
        var pending = new Pending(host.NextOperationId(), kind == "new" ? null : target, kind, direction);
        drawer.Pending.Add(pending);
        drawer.Open = true;
        Track(Spawn(session, drawer, pending, inherited, session.Cwd));
    }

    private void Track(Task task)
    {
        if (!task.IsCompleted) jobs.Add(task);
        _ = FinishAsync(task);
    }

    private async Task FinishAsync(Task task)
    {
        try { await task; }
        catch (Exception error) { Console.Error.WriteLine($"Terminal operation failed. {error.Message}"); }
        finally { jobs.Remove(task); }
    }

    private async Task Spawn(SessionState session, Drawer drawer, Pending action, string? inherited, string cwd)
    {
        LiveTerminal? terminal = null;
        var id = action.Kind == "restart" && action.Target is long existing ? existing : host.NextOperationId();
        try
        {
            var result = await Task.Run(() =>
            {
                var process = new LiveTerminal(inherited is not null && Directory.Exists(inherited) ? inherited : cwd,
                    (sender, update) => host.Post(() => OnOutput(id, sender, update)));
                return (process, frame: process.Snapshot());
            });
            terminal = result.process;
            if (!drawer.Pending.Remove(action) || host.Stopping.IsCancellationRequested ||
                host.Sessions.GetValueOrDefault(session.Id) != session ||
                action.Target is long target && !drawer.Tabs.ContainsKey(target)) return;
            if (action.Kind == "restart" && action.Target is null && drawer.Tabs.Count != 0) return;
            if (drawer.Tabs.TryGetValue(id, out var old)) Track(DisposeShell(old.Terminal));
            var tab = new Tab(id, session, terminal, result.frame);
            terminal = null;
            byId[id] = drawer.Tabs[id] = tab;
            tab.Terminal.Refresh();
            if (action.Kind != "restart" || drawer.Active is null) drawer.Active = id;
            if (action.Kind == "split" && action.Target is long first)
                drawer.Splits.Add(new(first, id, action.Direction!));
            Refresh(session, drawer);
            if (Watched(id)) host.Publish("terminal", Full(tab), c => Matches(c, id));
        }
        catch (Exception error)
        {
            if (!drawer.Pending.Remove(action))
            {
                if (host.Stopping.IsCancellationRequested || !drawers.ContainsKey(session.Id)) return;
                throw;
            }
            if (drawer.Tabs.Count == 0 && drawer.Pending.Count == 0) drawer.Open = false;
            Refresh(session, drawer);
            host.Notify("error", Wire.Tag(action.Kind == "restart" ? "terminal_restart" : "terminal_start",
                new JsonObject { ["error"] = error.Message }), session.Id);
        }
        finally
        {
            if (terminal is not null) await DisposeShell(terminal);
        }
    }

    private static Task DisposeShell(LiveTerminal terminal) => Task.Run(async () => await terminal.DisposeAsync());

    private void Close(Drawer drawer, long id)
    {
        if (!drawer.Tabs.Remove(id, out var tab)) throw Unknown();
        byId.Remove(id);
        drawer.Splits.RemoveAll(s => s.Contains(id));
        drawer.Pending.RemoveWhere(p => p.Target == id);
        if (drawer.Active == id) drawer.Active = drawer.Tabs.Values.LastOrDefault()?.Id;
        if (drawer.Tabs.Count == 0 && drawer.Pending.Count == 0)
        {
            drawer.Open = false;
            drawer.Height = 240;
        }
        Track(DisposeShell(tab.Terminal));
    }

    private void Unsubscribed(HostCall call)
    {
        if (call.Type != "session_status" || host.Stopping.IsCancellationRequested ||
            !drawers.TryGetValue(call.SessionId, out var drawer) || HasLive(call.SessionId) ||
            host.Subscribers("session_status").Any(c => c.SessionId == call.SessionId) ||
            !host.Sessions.TryGetValue(call.SessionId, out var session)) return;
        CloseSession(session, true);
        Refresh(session, drawer);
    }

    public void CloseSession(SessionState session, bool deleting)
    {
        if (!drawers.TryGetValue(session.Id, out var drawer)) return;
        drawer.Pending.Clear();
        if (deleting)
        {
            drawers.Remove(session.Id);
            foreach (var id in drawer.Tabs.Keys.ToArray()) Close(drawer, id);
            return;
        }
        foreach (var tab in drawer.Tabs.Values.Where(t => !t.Terminal.Exited))
            Track(StopIfIdle(tab, tab.Terminal.Activity));
    }

    private async Task StopIfIdle(Tab tab, long activity)
    {
        var idle = await Task.Run(tab.Terminal.IdleShell);
        if (idle && byId.GetValueOrDefault(tab.Id) == tab && tab.Terminal.Activity == activity &&
            IsSettled(tab.Session.Meta)) tab.Terminal.Stop();
    }

    private void Refresh(SessionState session, Drawer drawer)
    {
        var status = session.Status;
        status["terminals"] = List(drawer.Tabs.Values.Select(tab => new JsonObject
        {
            ["id"] = tab.Id, ["title"] = tab.Frame.Title, ["exited"] = tab.Frame.Exited
        }));
        status["active_terminal_id"] = drawer.Active;
        status["terminal_splits"] = List(drawer.Splits.Select(s => new JsonObject
        {
            ["first"] = s.First, ["second"] = s.Second, ["direction"] = s.Direction
        }));
        status["terminal_open"] = drawer.Open;
        status["terminal_height"] = drawer.Height;
        status["terminal_limit_reached"] = drawer.AtLimit;
        status["terminal_split_available"] = drawer.Active is long active && drawer.CanSplit(active);
        host.Invalidate("session_status", session.Id);
    }

    private static bool Matches(HostCall call, long id) => Number(call.Args["terminal_id"]) == id;
    private bool Watched(long id) => host.Subscribers("terminal").Any(call => Matches(call, id));

    private static JsonObject Full(Tab tab) => Wire.Tag("terminal_frame",
        new JsonObject { ["terminal_id"] = tab.Id, ["frame"] = tab.Frame.Full() });

    private void OnOutput(long id, LiveTerminal sender, LiveTerminal.Update output)
    {
        if (!byId.TryGetValue(id, out var tab) || tab.Terminal != sender) return;
        var previous = tab.Frame;
        tab.Frame = output.Frame;
        if (output.Error is not null) host.Notify("error", Wire.Tag("external", output.Error), tab.Session.Id);
        if (previous.Exited != output.Frame.Exited || previous.Title != output.Frame.Title)
            Refresh(tab.Session, drawers[tab.Session.Id]);
        if (!Watched(id)) return;
        var delta = output.Frame.Delta(previous, output.Bell, output.Clipboard);
        if (delta is not null)
            host.Publish("terminal", Wire.Tag("terminal_delta", new JsonObject { ["terminal_id"] = id, ["delta"] = delta }),
                call => Matches(call, id));
    }

    public async ValueTask DisposeAsync()
    {
        host.Unsubscribed -= Unsubscribed;
        host.Authorizing -= Authorize;
        host.Started -= Restore;
        foreach (var drawer in drawers.Values) drawer.Pending.Clear();
        var closing = byId.Values.Select(tab => DisposeShell(tab.Terminal)).ToArray();
        byId.Clear();
        drawers.Clear();
        await Task.WhenAll(closing.Concat(jobs.ToArray()));
    }
}
