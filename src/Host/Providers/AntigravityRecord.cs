using System.Text.Json.Nodes;
using Microsoft.Data.Sqlite;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed record AntigravityRecord(long? Index, bool Error, bool Generating, HashSet<long> Running)
{
    internal static string Transcript(string root, string id)
        => Path.Combine(root, "brain", id, ".system_generated", "logs", "transcript.jsonl");

    internal static Task<AntigravityRecord?> ReadAsync(string root, string id, CancellationToken cancel)
        => Task.Run<AntigravityRecord?>(() =>
        {
            var path = Path.Combine(root, "conversations", id + ".db");
            if (!File.Exists(path)) return null;
            var options = new SqliteConnectionStringBuilder
            {
                DataSource = path, Mode = SqliteOpenMode.ReadOnly, Pooling = false, DefaultTimeout = 1
            };
            try
            {
                using var db = new SqliteConnection(options.ToString());
                db.Open();
                long? latest = null;
                bool failed = false, generating = false;
                using var statement = db.CreateCommand();
                statement.CommandText = "SELECT idx, step_type FROM steps ORDER BY idx DESC LIMIT 1";
                using (var last = statement.ExecuteReader())
                    if (last.Read())
                    {
                        latest = last.GetInt64(0);
                        failed = last.GetInt64(1) == 17;
                    }
                var running = new HashSet<long>();
                statement.CommandText = "SELECT idx, status FROM steps WHERE status IN (6, 8)";
                using (var active = statement.ExecuteReader())
                    while (active.Read())
                        if (active.GetInt64(1) == 8) generating = true;
                        else running.Add(active.GetInt64(0));
                return new AntigravityRecord(latest, failed, generating, running);
            }
            catch (Exception error) when (error is SqliteException or InvalidCastException or IOException) { return null; }
        }, cancel);

    internal static async Task<List<JsonObject>> DescriptorsAsync(string root, string parent, CancellationToken cancel)
        => await Task.Run(async () =>
        {
            var folder = Path.Combine(root, "brain", parent, ".system_generated", "subagents");
            var result = new List<JsonObject>();
            if (!Directory.Exists(folder)) return result;
            try
            {
                foreach (var file in Directory.EnumerateFiles(folder, "*.json"))
                {
                    if (new FileInfo(file).LinkTarget is not null) continue;
                    var row = ParseObject(await File.ReadAllTextAsync(file, cancel));
                    if (row is not null && AccountFiles.FileName(row.Text("conversationId"))) result.Add(row);
                }
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
            return result.OrderBy(row => row.Number("spawnStepIndex")).ToList();
        }, cancel);

    internal static string Model(string raw)
    {
        var trimmed = raw.Trim();
        foreach (var suffix in new[] { "-minimal", "-low", "-medium", "-high", "-xhigh", "-max" })
            if (trimmed.Length > suffix.Length && trimmed.EndsWith(suffix, StringComparison.Ordinal)) return trimmed[..^suffix.Length];
        return trimmed;
    }

    internal static JsonObject? ProactiveUsage(IEnumerable<JsonObject> steps, long? since, JsonObject? current)
    {
        if (since is null) return current;
        long input = 0, cached = 0, output = 0;
        bool observed = false, sawCache = false;
        foreach (var row in steps)
        {
            if (row.Number("step_index") is not { } index || index <= since || row.Text("type") != "PLANNER_RESPONSE") continue;
            if (row.Number("input_tokens") is { } received) { input += received; observed = true; }
            if (row.Number("cache_read_tokens") is { } hit) { cached += hit; sawCache = true; observed = true; }
            if (row.Number("output_tokens") is { } sent) { output += sent; observed = true; }
        }
        if (!observed) return current;
        var usage = ProviderContent.Usage(input, output, sawCache ? cached : null);
        usage["turn_processed_tokens"] = input + output + cached;
        usage["used_tokens"] = current.Number("used_tokens");
        usage["context_window"] = current.Number("context_window");
        usage["cost_usd"] = current?["cost_usd"]?.DeepClone();
        return usage;
    }

    internal static async Task<JsonObject?> ImageAsync(string path, string? declared, CancellationToken cancel)
    {
        if (declared is not null && !declared.StartsWith("image/", StringComparison.Ordinal)) return null;
        try
        {
            var file = new FileInfo(path);
            if (!file.Exists || file.LinkTarget is not null || file.Length > 32 * 1024 * 1024) return null;
            var bytes = await File.ReadAllBytesAsync(file.FullName, cancel);
            string? mime = bytes switch
            {
                [0x89, 0x50, 0x4e, 0x47, ..] => "image/png", [0xff, 0xd8, 0xff, ..] => "image/jpeg",
                [0x47, 0x49, 0x46, 0x38, ..] => "image/gif",
                [0x52, 0x49, 0x46, 0x46, _, _, _, _, 0x57, 0x45, 0x42, 0x50, ..] => "image/webp",
                _ => null
            };
            return mime is null ? null : new JsonObject { ["media_type"] = mime, ["data_base64"] = Convert.ToBase64String(bytes) };
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException) { return null; }
    }
}

internal sealed partial class AntigravitySession
{
    private readonly TranscriptReader rootTranscript = new();
    private readonly List<JsonObject> recent = [];
    private readonly SemaphoreSlim transcriptLock = new(1, 1);
    private long? seen;
    private string? lastServed;

    private async Task StartMonitorAsync(CancellationToken cancel)
    {
        seen = resumed ? (await AntigravityRecord.ReadAsync(StateDirectory, NativeId, cancel))?.Index : -1;
        lastServed = Model is null ? null : AntigravityRecord.Model(Model);
        rootTranscript.Path = AntigravityRecord.Transcript(StateDirectory, NativeId);
        foreach (var prior in await AntigravityRecord.DescriptorsAsync(StateDirectory, NativeId, cancel))
            ignored.Add(prior.Required("conversationId"));
        await PollModelsAsync(false, cancel);
    }

    private async Task PollModelsAsync(bool notify, CancellationToken cancel)
    {
        await transcriptLock.WaitAsync(cancel);
        try { await ReadModelsAsync(notify, cancel); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Warn(e.Message); }
        finally { transcriptLock.Release(); }
    }

    private async Task ReadModelsAsync(bool notify, CancellationToken cancel)
    {
        if (!File.Exists(rootTranscript.Path)) return;
        foreach (var row in await rootTranscript.ReadAsync(null, cancel))
        {
            if (notify && proactive) recent.Add(row);
            if (row.Text("type") != "PLANNER_RESPONSE" || row.Trimmed("model") is not { } raw) continue;
            var next = AntigravityRecord.Model(raw);
            if (notify && lastServed is not null && lastServed != next)
            {
                FlushText();
                Emit(AgentKind.ServedModel, new JsonObject { ["model"] = next, ["from"] = lastServed });
            }
            lastServed = next;
        }
    }

    private async Task MonitorAsync()
    {
        while (!Stopping.IsCancellationRequested)
        {
            await Task.Delay(200, Stopping);
            if (!HasChildren && TurnId is null && tracked.Count == 0) continue;
            try
            {
                if (HasChildren || TurnId is not null && tracked.Count > 0) await PollChildrenAsync();
                if (TurnId is null) continue;
                await PollModelsAsync(true, Stopping);
                if (!proactive) { recent.Clear(); continue; }
                var id = TurnId;
                var db = await AntigravityRecord.ReadAsync(StateDirectory, NativeId, Stopping);
                if (id != TurnId || !proactive || db?.Generating == true) continue;
                if (db?.Error == true && (seen is null || db.Index > seen))
                {
                    seen = db.Index;
                    FlushText();
                    Finish("failed");
                }
                else
                {
                    if (!proactiveUsage) continue;
                    var last = recent.Where(row => seen is null || row.Number("step_index") > seen)
                        .OrderBy(row => row.Number("step_index")).LastOrDefault();
                    if (last.Text("type") != "PLANNER_RESPONSE" || last.Text("status") != "DONE" || last.Rows("tool_calls").Any()) continue;
                    var usage = AntigravityRecord.ProactiveUsage(recent, seen, LastUsage);
                    seen = last.Number("step_index");
                    BackgroundTools();
                    FlushText();
                    Finish(usage: usage);
                }
                proactive = false;
                recent.Clear();
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidDataException)
            {
                Warn($"Could not read Antigravity activity. {e.Message}");
                await Task.Delay(TimeSpan.FromSeconds(2), Stopping);
            }
        }
    }
}
