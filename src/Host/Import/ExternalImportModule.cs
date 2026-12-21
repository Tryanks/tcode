using System.Text.Json.Nodes;
using Tcode.Host.Providers;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Import;

public sealed class ExternalImportModule : IHostModule, IAsyncDisposable
{
    private HostRuntime host = null!;
    private long run;
    private readonly Dictionary<string, JsonObject> statuses = new(StringComparer.Ordinal);
    private readonly Dictionary<string, Task> active = new(StringComparer.Ordinal);
    private readonly Func<IEnumerable<HistoryRoot>>? supplied;
    private readonly string? desktop;

    public ExternalImportModule()
    {
        if (OperatingSystem.IsMacOS())
            desktop = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
                "Library", "Application Support", "Claude", "claude-code-sessions");
    }

    internal ExternalImportModule(IEnumerable<HistoryRoot> roots, string? desktop)
    {
        supplied = () => roots;
        this.desktop = desktop;
    }

    public void Register(HostRuntime runtime)
    {
        host = runtime;
        host.Query("scan_external_history", ScanAsync);
        host.Command("start_external_import", Start);
        host.Topic("external_import", call =>
        {
            RequireAccess(call);
            return Status(call.Args.Required("project_id"));
        });
    }

    private static void RequireAccess(HostCall call)
    {
        if (!call.Peer.Full) throw new ProtocolException("out_of_scope", "Importing history requires full access.");
    }

    private HistoryRoot[] Roots()
    {
        if (supplied != null) return supplied().ToArray();
        var profiles = host.Providers is IProviderCatalog providers
            ? providers.Catalog.Profiles.AsEnumerable() : new HarnessProfiles(host).All();
        return profiles.Where(p => p.Kind is "claude_code" or "codex")
            .Select(p => new HistoryRoot(p.Kind, p.Builtin ? null : p.Id,
                p.ConfigDirectory(p.Command(new(), host.DataDirectory, false)))).ToArray();
    }

    private HashSet<string> Known()
    {
        var ids = new HashSet<string>(StringComparer.Ordinal);
        foreach (var session in host.Sessions.Values)
        {
            if (session.Meta.Text("imported_from") is { } from) ids.Add(from);
            var resume = session.Meta.Object("resume_cursor");
            if (resume.Text("session_id") is { } claude) ids.Add("claude:" + claude);
            if (resume.Text("thread_id") is { } codex) ids.Add("codex:" + codex);
        }
        return ids;
    }

    private async Task<JsonObject> ScanAsync(HostCall call)
    {
        RequireAccess(call);
        var known = Known();
        var roots = Roots();
        var exclude = host.Projects.Values.Select(p => p.Required("root")).ToArray();
        var result = await Task.Run(() => new ExternalHistory(roots, desktop, call.Cancel).Scan()
            .Describe(known, exclude), call.Cancel);
        return Wire.Tag("external_history", result);
    }

    private JsonObject Status(string project) => Wire.Tag("external_import_status_replaced", new JsonObject
    {
        ["project_id"] = project, ["status"] = statuses.GetValueOrDefault(project)?.DeepClone()
    });

    private JsonObject Start(HostCall call)
    {
        RequireAccess(call);
        var id = call.Args.Required("project_id");
        if (!host.Projects.TryGetValue(id, out var project)) return Wire.Tag("external_import_started", false);
        if (active.TryGetValue(id, out var operation) && !operation.IsCompleted)
            throw new ProtocolException("import_in_progress", $"An import is already running for project {id}.");
        if (call.Args["threads"] is not JsonArray requested || requested.Count == 0 || requested.Any(t => t is not JsonObject))
            throw new ProtocolException("decode_error", "Choose at least one thread to import.");
        var selection = requested.OfType<JsonObject>().Select(t => (Id: t.Required("external_id"), File: t.Required("file"))).ToArray();
        var roots = Roots();
        var number = ++run;
        active[id] = ImportAsync(id, project, roots, selection, number);
        return Wire.Tag("external_import_started", true);
    }

    private async Task ImportAsync(string id, JsonObject project, HistoryRoot[] roots, (string Id, string File)[] selected, long number)
    {
        var cancel = host.Stopping;
        int imported = 0, skipped = 0, done = 0;
        var failed = new JsonArray();
        void Update(JsonObject state)
        {
            if (host.Projects.GetValueOrDefault(id) != project) { statuses.Remove(id); return; }
            statuses[id] = new JsonObject { ["run_id"] = number, ["state"] = state };
            host.Publish("external_import", Status(id), sub => sub.Args.Text("project_id") == id);
        }
        void Progress(string name) => Update(Wire.Tag("progress", new JsonObject
        {
            ["done"] = done, ["total"] = selected.Length, ["tool"] = name
        }));
        try
        {
            Progress("");
            var history = await Task.Run(() => new ExternalHistory(roots, desktop, cancel).Scan(), cancel);
            var root = project.Required("root");
            var canonical = ExternalHistory.Canonical(root);
            foreach (var requested in selected)
            {
                cancel.ThrowIfCancellationRequested();
                if (host.Projects.GetValueOrDefault(id) != project || project.Text("root") != root) break;
                string name = "";
                try
                {
                    if (Known().Contains(requested.Id)) { skipped++; continue; }
                    if (!history.Threads.TryGetValue(requested.Id, out var thread) ||
                        !ExternalHistory.Paths.Equals(thread.File, requested.File) ||
                        !ExternalHistory.Paths.Equals(ExternalHistory.Canonical(thread.Cwd), canonical))
                        throw new InvalidDataException("This history entry is no longer available for the project. Scan again.");
                    name = thread.Name;
                    var importedThread = await Task.Run(() =>
                    {
                        var transcript = thread.Claude ? ClaudeHistory.Read(thread, cancel) : CodexHistory.Read(thread, history, cancel);
                        return transcript.ToSession(thread, id, root);
                    }, cancel);
                    if (host.Projects.GetValueOrDefault(id) != project || project.Text("root") != root) break;
                    if (importedThread == null || Known().Contains(thread.Id)) { skipped++; continue; }
                    host.Sessions.Add(importedThread.Id, importedThread);
                    host.Changed();
                    try
                    {
                        await host.FlushAsync(cancel);
                    }
                    catch
                    {
                        host.Sessions.Remove(importedThread.Id);
                        host.Changed();
                        throw;
                    }
                    if (host.Sessions.ContainsKey(importedThread.Id)) host.SessionsDriver?.Restore(importedThread);
                    imported++;
                }
                catch (Exception error) when (error is not OperationCanceledException)
                {
                    failed.Add(new JsonObject { ["file"] = requested.File, ["error"] = error.Message });
                }
                finally { done++; Progress(name); }
            }
        }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested) { return; }
        catch (Exception error)
        {
            failed.Add(new JsonObject { ["file"] = project.Text("root"), ["error"] = error.Message });
        }
        finally
        {
            host.Invalidate("index");
            host.Invalidate("space_index");
            Update(Wire.Tag("finished", new JsonObject { ["imported"] = imported, ["skipped"] = skipped, ["failed"] = failed }));
        }
    }

    public async ValueTask DisposeAsync() => await Task.WhenAll(active.Values.ToArray());
}
