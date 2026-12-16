using System.Text.Json;
using System.Text.Json.Nodes;
using Tcode.Remote;
using static Tcode.Host.WorkspaceAccess;

namespace Tcode.Host;

public sealed partial class RemoteModule
{
    private readonly Dictionary<string, string> activeTransfers = [];
    private readonly HashSet<string> arrivingThreads = new(StringComparer.Ordinal);
    private readonly HashSet<string> arrivingRoots = new(PathComparer);
    private JsonObject Arrivals => (host.Extras["moves_in"] ??= new JsonObject()).AsObject();
    private JsonObject Senders => (host.Extras["move_sources"] ??= new JsonObject()).AsObject();
    private JsonObject Redirects => (host.Extras["moved_threads"] ??= new JsonObject()).AsObject();

    private static ProtocolException Busy() => new("move_busy", "This transfer is already in progress.");
    private static JsonObject MoveState(JsonObject state) => Wire.Tag("move_state", state);
    private static JsonObject Committed(string project) => Wire.Tag("move_committed", new JsonObject { ["project_id"] = project });

    private void CheckThreads(JsonObject request)
    {
        if (request["thread_ids"] is not JsonArray threads) throw new InvalidDataException("Missing thread identifiers.");
        var known = new HashSet<string>(PathComparer);
        foreach (var item in threads)
        {
            var id = MoveArchives.Safe(item!.GetValue<string>());
            if (!known.Add(id)) throw new InvalidDataException("Duplicate incoming thread identifier.");
            if (host.Sessions.ContainsKey(id) || arrivingThreads.Contains(id))
                throw new ProtocolException("thread_exists", $"This machine already has thread {id}.");
        }
    }

    private static string Absolute(string value)
    {
        var path = value.Trim();
        if (path == "~" || path.StartsWith("~/", StringComparison.Ordinal) || path.StartsWith("~\\", StringComparison.Ordinal))
            path = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), path.Length > 1 ? path[2..] : "");
        if (!Path.IsPathFullyQualified(path)) throw new ProtocolException("invalid_move_root", "Choose an absolute destination path.");
        return LocalPath(path);
    }

    private bool Taken(string path)
    {
        bool Overlaps(string root) => Within(root, path) || Within(path, root);
        return Path.GetDirectoryName(path) == null || Overlaps(LocalPath(host.DataDirectory)) ||
            arrivingRoots.Any(Overlaps) || host.Projects.Values.Any(p => Overlaps(LocalPath(p.Required("root"))));
    }

    private string ArrivalRoot(string value, bool placed = false)
    {
        var path = Absolute(value);
        if (Taken(path) || File.Exists(path) || !placed && Directory.Exists(path) && Directory.EnumerateFileSystemEntries(path).Any())
            throw new ProtocolException("invalid_move_root", "Choose an unused destination outside any existing project or Tcode profile.");
        return path;
    }

    private string SuggestedRoot(string name)
    {
        var parent = Absolute((string?)host.Settings["new_project_dir"] ?? "~/TcodeProjects");
        if (Within(LocalPath(host.DataDirectory), parent) || host.Projects.Values.Any(p => Within(LocalPath(p.Required("root")), parent)))
            throw new ProtocolException("invalid_move_root", "The default project directory is inside an existing project.");
        var leaf = Path.GetFileName(name.Replace('\\', '/').TrimEnd('/'));
        if (leaf is "" or "." or ".." || leaf.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0) leaf = "project";
        for (int n = 1; n <= 10000; n++)
        {
            var path = Path.Combine(parent, n == 1 ? leaf : $"{leaf}-{n}");
            if (!Taken(path) && !File.Exists(path) && (!Directory.Exists(path) || !Directory.EnumerateFileSystemEntries(path).Any()))
                return path;
        }
        throw new ProtocolException("invalid_move_root", "There is no available destination.");
    }

    private async Task<JsonObject> ArriveAsync(HostPeer peer, string kind, JsonObject request, CancellationToken cancel)
    {
        if (native.Registry?.AcceptProjects != true)
            throw new ProtocolException("machine_refuses", "This machine is not accepting projects.");
        try
        {
            if (kind == "move_preflight")
            {
                CheckThreads(request);
                if (request["root"] != null) _ = ArrivalRoot(request.Required("root"));
                return Wire.Tag("move_preflight", new JsonObject { ["default_root"] = SuggestedRoot(request.Required("project_name")) });
            }
            if (kind is "move_begin" or "move_commit") ProtectJournal();
            var id = MoveArchives.Safe(request.Required("move_id"));
            var machine = peer.MachineId!;
            if ((string?)Senders[id] is string owner && owner != machine)
                throw RemoteAccess.Outside("project transfer");
            if ((string?)Arrivals[id] is string project)
            {
                await host.FlushAsync(cancel);
                return kind switch
                {
                    "move_status" => MoveState(Wire.Tag("committed", new JsonObject { ["project_id"] = project })),
                    "move_commit" => Committed(project),
                    "move_abort" => Wire.Tag("done"),
                    "move_begin" => Wire.Tag("move_begun", new JsonObject
                    {
                        ["received"] = new JsonArray(Rows(request["parts"]).Select(p =>
                            (JsonNode)new JsonArray(p.Required("name"), p["size"]!.DeepClone())).ToArray())
                    }),
                    _ => throw new ProtocolException("move_committed", "This project has already been transferred.")
                };
            }
            if (!activeTransfers.TryAdd(id, machine))
            {
                if (kind == "move_status" && activeTransfers[id] == machine) return MoveState(Wire.Tag("staging"));
                throw Busy();
            }
            try
            {
                var stage = new MoveStage(host.DataDirectory, id, machine);
                switch (kind)
                {
                    case "move_begin":
                        CheckThreads(request);
                        _ = ArrivalRoot(request.Required("root"), File.Exists(stage.Placement));
                        if (!RemoteProtocol.ValidText(request.Required("project_name")))
                            throw new InvalidDataException("Invalid project name.");
                        var held = await stage.BeginAsync(request, cancel);
                        return Wire.Tag("move_begun", new JsonObject { ["received"] = held });
                    case "move_chunk":
                        var received = await stage.AppendAsync(request, cancel);
                        return Wire.Tag("move_progress", new JsonObject { ["received"] = received });
                    case "move_abort":
                        _ = await stage.ReadAsync(cancel);
                        if (File.Exists(stage.Placement)) throw Busy();
                        await Task.Run(stage.Discard, cancel);
                        return Wire.Tag("done");
                    case "move_status":
                        var staged = await stage.ReadAsync(cancel);
                        return MoveState(Wire.Tag(staged == null ? "unknown" : "staging"));
                    case "move_commit":
                        return await CommitArrivalAsync(peer, id, stage);
                    default: throw new ProtocolException("decode_error", "Unknown transfer request.");
                }
            }
            finally { activeTransfers.Remove(id); }
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or JsonException
            or InvalidOperationException or InvalidDataException or ArgumentException or FormatException)
        { throw new ProtocolException("move_failed", error.Message); }
    }

    private async Task<JsonObject> CommitArrivalAsync(HostPeer peer, string id, MoveStage stage)
    {
        var header = await stage.ReadAsync(host.Stopping) ?? throw new ProtocolException("move_not_staged", "No transfer has arrived.");
        CheckThreads(header);
        var root = ArrivalRoot(header.Required("root"), File.Exists(stage.Placement));
        var ids = RemoteProtocol.Strings(header["thread_ids"]);
        arrivingRoots.Add(root);
        arrivingThreads.UnionWith(ids);
        try
        {
            var profiles = host.Settings["profiles"]?.DeepClone().AsObject() ?? new();
            var result = await Task.Run(() => MovePlacement.InstallAsync(host.DataDirectory, stage, id, header, root,
                peer.Name ?? peer.MachineId!, profiles, host.Stopping), host.Stopping);
            if (!native.Access.Current(peer) || native.Registry?.AcceptProjects != true)
                throw RemoteAccess.Outside("project transfer");
            if (ids.Any(host.Sessions.ContainsKey) || host.Projects.ContainsKey(result.Id)) throw Busy();
            host.Projects.Add(result.Id, result.Project);
            foreach (var state in result.Sessions) host.Sessions.Add(state.Id, state);
            try
            {
                foreach (var state in result.Sessions) host.SessionsDriver?.Restore(state);
            }
            catch
            {
                foreach (var state in result.Sessions)
                {
                    host.Sessions.Remove(state.Id);
                    host.SessionsDriver?.Forget(state);
                }
                host.Projects.Remove(result.Id);
                throw;
            }
            Arrivals[id] = result.Id;
            Senders[id] = peer.MachineId;
            foreach (var state in result.Sessions) Redirects.Remove(state.Id);
            ProjectChanged();
            await host.FlushAsync();
            try { await Task.Run(stage.Discard); }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException)
            { ReportCleanup(error); }
            return Committed(result.Id);
        }
        finally
        {
            arrivingRoots.Remove(root);
            arrivingThreads.ExceptWith(ids);
        }
    }

    private void ProjectChanged()
    {
        host.Changed();
        host.Invalidate("index");
        host.Invalidate("space_index");
        host.Invalidate("scope");
    }

    private void ReportCleanup(Exception error)
        => host.Notify("error", Wire.Tag("move_left_behind", new JsonObject { ["error"] = error.Message }));
}
