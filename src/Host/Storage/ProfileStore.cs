using System.Runtime.CompilerServices;
using System.Text;
using System.Text.Json.Nodes;
using Microsoft.Data.Sqlite;
using ZstdSharp;

namespace Tcode.Host;

public sealed partial class ProfileStore : IHostModule, IHostPersistence, IAsyncDisposable
{
    private readonly FileStream ownership;
    private readonly SqliteConnection db;
    private readonly HostRuntime host;
    private readonly SemaphoreSlim writing = new(1, 1);
    private readonly CancellationTokenSource finish = new();
    private bool closed;
    private Task? background;
    private long version;
    private long persisted;
    private Dictionary<string, Snapshot> previous = new(StringComparer.Ordinal);
    private string? globals;
    private string? settings;
    private readonly Dictionary<string, string> projects = new(StringComparer.Ordinal);
    private readonly record struct Snapshot(EventLog Source, long Revision, int Count, string Meta, string Extras);
    private readonly ConditionalWeakTable<JsonObject, byte[]> unreadable = new();
    private readonly record struct Row(int Position, byte[] Bytes, bool Encoded);
    private sealed record Delta(string Id, List<Row> Events, Snapshot Header, bool Replace, int Compacted);

    private ProfileStore(HostRuntime runtime, FileStream file, SqliteConnection database)
    {
        host = runtime;
        ownership = file;
        db = database;
    }

    internal static bool Initialized(string root)
    {
        var file = Path.Combine(root, "managed", "profile.sqlite3");
        if (!File.Exists(file)) return false;
        using var connection = new SqliteConnection(new SqliteConnectionStringBuilder
        {
            DataSource = file, Mode = SqliteOpenMode.ReadOnly, Pooling = false
        }.ToString());
        connection.Open();
        using var check = connection.CreateCommand();
        check.CommandText = "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'profile'";
        if (check.ExecuteScalar() == null) return false;
        check.CommandText = "SELECT 1 FROM profile WHERE id = 1";
        return check.ExecuteScalar() != null;
    }

    public static async Task<ProfileStore> OpenAsync(HostRuntime runtime, Action<JsonObject>? progress = null,
        CancellationToken cancel = default)
    {
        var root = runtime.DataDirectory;
        var file = ProfilePaths.Own(root);
        var managed = Path.Combine(root, "managed");
        SqliteConnection? connection = null;
        try
        {
            ProfilePaths.CreatePrivateDirectory(managed);
            connection = new SqliteConnection(new SqliteConnectionStringBuilder
            {
                DataSource = Path.Combine(managed, "profile.sqlite3"),
                Pooling = false, ForeignKeys = true, DefaultTimeout = 5
            }.ToString());
            var store = new ProfileStore(runtime, file, connection);
            await Task.Run(() => store.Initialize(progress, cancel), cancel);
            runtime.Register(store);
            return store;
        }
        catch
        {
            connection?.Dispose();
            file.Dispose();
            throw;
        }
    }

    public void Register(HostRuntime runtime)
    {
        runtime.Persistence = this;
        runtime.StateChanged += Schedule;
        runtime.Started += StartMigration;
    }

    private void Initialize(Action<JsonObject>? progress, CancellationToken cancel)
    {
        db.Open();
        using var schema = db.CreateCommand();
        schema.CommandText = "PRAGMA user_version;";
        int revision = Convert.ToInt32(schema.ExecuteScalar());
        if (revision is not (0 or 1 or 2)) throw new InvalidDataException($"Unsupported managed profile version {revision}.");
        schema.CommandText = """
            PRAGMA journal_mode=WAL;
            PRAGMA synchronous=FULL;
            CREATE TABLE IF NOT EXISTS profile(id INTEGER PRIMARY KEY CHECK(id=1), settings TEXT NOT NULL, extras TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS projects(id TEXT PRIMARY KEY, body TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS sessions(id TEXT PRIMARY KEY, meta TEXT NOT NULL, extras TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS history(
                id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
                position INTEGER NOT NULL,
                event BLOB NOT NULL,
                PRIMARY KEY(id,position)
            ) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS history_import(
                id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
                moved INTEGER NOT NULL CHECK(moved >= 0 AND moved <= total),
                total INTEGER NOT NULL CHECK(total > 0),
                fingerprint BLOB NOT NULL
            );
            CREATE INDEX IF NOT EXISTS pending_import ON history_import(id) WHERE moved < total;
            """;
        schema.ExecuteNonQuery();
        if (revision == 0)
        {
            schema.CommandText = "PRAGMA user_version=1";
            schema.ExecuteNonQuery();
        }
        migration = ReadProgress();
        if ((revision == 2) != (migration != null))
            throw new InvalidDataException("Incomplete history migration metadata.");
        var reader = new LegacyReader(host, progress, cancel);
        schema.CommandText = "SELECT settings,extras FROM profile WHERE id=1";
        using (var row = schema.ExecuteReader())
        {
            if (row.Read())
            {
                settings = row.GetString(0);
                globals = row.GetString(1);
            }
        }
        if (settings == null)
        {
            if (migration != null) throw new InvalidDataException("Missing profile during history migration.");
            reader.Load();
            NormalizeWorkspaces();
            reader.AssignProjects();
            Commit(Capture(reader.Sources), cancel, reader.Sources);
            migration = ReadProgress();
        }
        else
        {
            host.Settings = HostSettings.Load(JsonNode.Parse(settings)!.AsObject());
            host.Extras = JsonNode.Parse(globals!)!.AsObject();
            LoadState(reader, cancel);
            NormalizeWorkspaces();
            reader.AssignProjects();
            reader.Repair();
        }
    }

    private void NormalizeWorkspaces()
    {
        foreach (var project in host.Projects.Values) Normalize(project, "root");
        foreach (var session in host.Sessions.Values) Normalize(session.Meta, "cwd");

        static void Normalize(JsonObject obj, string key)
        {
            if (obj[key] is not JsonValue value || !value.TryGetValue<string>(out var path)
                || !Path.IsPathFullyQualified(path) || !path.Split(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar).Contains(".."))
                return;
            obj[key] = Path.GetFullPath(path);
        }
    }

    private void LoadState(LegacyReader reader, CancellationToken cancel)
    {
        using var cmd = db.CreateCommand();
        cmd.CommandText = "SELECT id,body FROM projects ORDER BY rowid";
        using (var cursor = cmd.ExecuteReader())
        {
            while (cursor.Read())
            {
                var id = cursor.GetString(0);
                var row = cursor.GetString(1);
                projects.Add(id, row);
                host.Projects.Add(id, JsonNode.Parse(row)!.AsObject());
            }
        }
        cmd.CommandText = "SELECT id,meta,extras FROM sessions ORDER BY rowid";
        using (var cursor = cmd.ExecuteReader())
        {
            while (cursor.Read())
            {
                cancel.ThrowIfCancellationRequested();
                var id = cursor.GetString(0);
                var meta = cursor.GetString(1);
                var extras = cursor.GetString(2);
                var session = new SessionState(id)
                {
                    Meta = JsonNode.Parse(meta)!.AsObject(), Extras = JsonNode.Parse(extras)!.AsObject()
                };
                host.Sessions.Add(id, session);
                previous.Add(id, new(session.Records, 0, 0, meta, extras));
            }
        }
        if (migration != null) ResumeMigration(reader);
        cmd.CommandText = "SELECT id,position,event FROM history ORDER BY id,position";
        using var events = cmd.ExecuteReader();
        using var decoder = new Decompressor();
        while (events.Read())
        {
            cancel.ThrowIfCancellationRequested();
            string id = events.GetString(0);
            var records = host.Sessions[id].Records;
            long position = events.GetInt64(1);
            if (position < 0 || position - records.Count > 4096)
                throw new InvalidDataException($"Invalid history position for {id} at {position}.");
            while (position > records.Count) records.Add(LegacyCodec.Unreadable($"Missing record {records.Count}"));
            var encoded = events.GetFieldValue<byte[]>(2);
            JsonObject record;
            try
            {
                var bytes = decoder.Unwrap(encoded, 512 * 1024 * 1024);
                record = LegacyCodec.ParseRecord(bytes);
            }
            catch (ZstdException error)
            {
                record = LegacyCodec.Unreadable(error.Message);
                unreadable.Add(record, encoded);
            }
            if (position == records.Count) records.Add(record);
            else records[(int)position] = record;
        }
        foreach (var (id, session) in host.Sessions)
            previous[id] = previous[id] with { Count = session.Records.Count, Revision = session.Records.Revision };
    }

    private void Schedule()
    {
        version++;
        if (!closed && (background == null || background.IsCompleted))
            background = PersistChangesAsync();
    }

    private async Task PersistChangesAsync()
    {
        try
        {
            while (!closed && version != persisted)
            {
                await Task.Delay(TimeSpan.FromMilliseconds(100), finish.Token);
                await FlushAsync(finish.Token);
            }
        }
        catch (OperationCanceledException) when (finish.IsCancellationRequested) { }
        catch (Exception error)
        {
            host.Notify("error", Wire.Tag("persist_session", new JsonObject { ["error"] = error.Message }));
            Console.Error.WriteLine($"Cannot save the Tcode profile: {error.Message}");
        }
    }

    public Task FlushAsync(CancellationToken cancel = default)
        => host.OnHostAsync(() => WriteAsync(cancel));

    private async Task WriteAsync(CancellationToken cancel)
    {
        await writing.WaitAsync(cancel);
        try
        {
            var batch = Capture();
            if (batch.Changes)
                await Task.Run(() => Commit(batch, cancel), cancel);
            if (migration != null && batch.DiscardHistory) PublishMigration(ReadProgress());
            foreach (var change in batch.Sessions)
                change.Header.Source.Compacted.RemoveRange(0, change.Compacted);
            persisted = batch.Version;
        }
        finally { writing.Release(); }
    }

    private sealed record Batch(long Version, string Settings, string Globals, Dictionary<string, string> Projects,
        string[] RemovedProjects, List<Delta> Sessions, string[] RemovedSessions, bool RootChanged)
    {
        internal bool DiscardHistory => RemovedSessions.Length > 0 || Sessions.Any(item => item.Replace);
        internal bool Changes => RootChanged || Projects.Count > 0 || RemovedProjects.Length > 0
            || Sessions.Count > 0 || RemovedSessions.Length > 0;
    }

    private static bool TemporaryDraft(SessionState session) =>
        (string?)session.Meta["draft_text"] == "" && session.Records.Count == 0 &&
        session.Meta["worktree"] == null && session.Meta["resume_cursor"] == null &&
        session.Meta["archived_at"] == null && session.Meta["parent_session_id"] == null &&
        session.Extras["queue"] is not JsonArray { Count: > 0 } &&
        session.Extras["pending_steers"] is not JsonObject { Count: > 0 } &&
        session.Extras["review_comments"] is not JsonArray { Count: > 0 };

    private Batch Capture(Dictionary<string, LegacyReader.Source>? sources = null)
    {
        var configuration = (JsonObject)host.Settings.DeepClone();
        if (configuration["source_control"] is JsonObject source) source.Remove("status");
        var nextSettings = configuration.ToJsonString();
        var saved = host.Extras.DeepClone().AsObject();
        saved.Remove("tcode_update");
        saved.Remove("login_shell_unread");
        var nextGlobals = saved.ToJsonString();
        var updates = new Dictionary<string, string>(StringComparer.Ordinal);
        foreach (var (id, project) in host.Projects)
        {
            var body = project.ToJsonString();
            if (projects.GetValueOrDefault(id) != body) updates.Add(id, body);
        }
        var sessions = new List<Delta>();
        var removed = previous.Keys.ToHashSet(StringComparer.Ordinal);
        foreach (var (id, session) in host.Sessions)
        {
            if (TemporaryDraft(session)) continue;
            removed.Remove(id);
            var log = session.Records;
            var current = new Snapshot(log, log.Revision, log.Count, session.Meta.ToJsonString(), session.Extras.ToJsonString());
            var known = previous.TryGetValue(id, out var prior);
            if (known && prior == current && log.Compacted.Count == 0) continue;
            bool replace = known && (prior.Source != log || prior.Revision != log.Revision || prior.Count > current.Count);
            int start = replace ? 0 : prior.Count;
            if (sources != null && sources.TryGetValue(id, out var history)) start = history.Count;
            var events = new List<Row>(log.Count - start);
            foreach (int row in log.Compacted)
                if (row < start) CaptureRow(row);
            for (int row = start; row < log.Count; row++) CaptureRow(row);
            sessions.Add(new(id, events, current, replace, log.Compacted.Count));

            void CaptureRow(int row)
            {
                var record = log[row];
                events.Add(unreadable.TryGetValue(record, out var encoded)
                    ? new(row, encoded, true)
                    : new(row, Encoding.UTF8.GetBytes(record.ToJsonString()), false));
            }
        }
        return new(version, nextSettings, nextGlobals, updates, projects.Keys.Except(host.Projects.Keys).ToArray(),
            sessions, removed.ToArray(), nextSettings != settings || nextGlobals != globals);
    }

    private void Commit(Batch batch, CancellationToken cancel, Dictionary<string, LegacyReader.Source>? sources = null)
    {
        using var transaction = db.BeginTransaction();
        using var cmd = db.CreateCommand();
        cmd.Transaction = transaction;
        if (batch.RootChanged)
            Run("INSERT OR REPLACE INTO profile(id,settings,extras) VALUES (1,$a,$b)", batch.Settings, batch.Globals);
        foreach (var removed in batch.RemovedSessions) Run("DELETE FROM sessions WHERE id=$a", removed);
        foreach (var removed in batch.RemovedProjects) Run("DELETE FROM projects WHERE id=$a", removed);
        foreach (var (id, entry) in batch.Projects)
            Run("INSERT OR REPLACE INTO projects(id,body) VALUES ($a,$b)", id, entry);
        using var compressor = new Compressor(3);
        foreach (var item in batch.Sessions)
        {
            cancel.ThrowIfCancellationRequested();
            Run("""
                INSERT INTO sessions(id,meta,extras) VALUES ($a,$b,$c)
                ON CONFLICT(id) DO UPDATE SET meta=excluded.meta, extras=excluded.extras
                """, item.Id, item.Header.Meta, item.Header.Extras);
            if (item.Replace)
            {
                Run("DELETE FROM history WHERE id=$a", item.Id);
                Run("DELETE FROM history_import WHERE id=$a", item.Id);
            }
            if (sources != null && sources.TryGetValue(item.Id, out var source))
                Run("INSERT INTO history_import(id,moved,total,fingerprint) VALUES ($a,0,$b,$c)",
                    item.Id, source.Count, source.Fingerprint);
            foreach (var row in item.Events)
            {
                cancel.ThrowIfCancellationRequested();
                Run("""
                    INSERT INTO history(id,position,event) VALUES ($a,$b,$c)
                    ON CONFLICT(id,position) DO UPDATE SET event=excluded.event
                    """, item.Id, row.Position, row.Encoded ? row.Bytes : compressor.Wrap(row.Bytes).ToArray());
            }
        }
        if (sources is { Count: > 0 }) SetMigrationVersion(cmd, true);
        else if (migration != null && batch.DiscardHistory)
        {
            cmd.CommandText = "SELECT 1 FROM history_import WHERE moved < total LIMIT 1";
            if (cmd.ExecuteScalar() == null) SetMigrationVersion(cmd, false);
        }
        cancel.ThrowIfCancellationRequested();
        transaction.Commit();
        globals = batch.Globals;
        settings = batch.Settings;
        foreach (var id in batch.RemovedSessions) previous.Remove(id);
        foreach (var id in batch.RemovedProjects) projects.Remove(id);
        foreach (var (id, entry) in batch.Projects) projects[id] = entry;
        foreach (var item in batch.Sessions) previous[item.Id] = item.Header;

        void Run(string sql, object a, object? b = null, object? c = null)
        {
            cmd.CommandText = sql;
            cmd.Parameters.Clear();
            cmd.Parameters.AddWithValue("$a", a);
            if (b != null) cmd.Parameters.AddWithValue("$b", b);
            if (c != null) cmd.Parameters.AddWithValue("$c", c);
            cmd.ExecuteNonQuery();
        }
    }

    public async ValueTask DisposeAsync()
    {
        if (closed) return;
        closed = true;
        host.StateChanged -= Schedule;
        host.Started -= StartMigration;
        await finish.CancelAsync();
        try
        {
            if (moving != null) await moving;
            if (background != null) await background;
            await FlushAsync();
        }
        finally
        {
            await db.DisposeAsync();
            await ownership.DisposeAsync();
            finish.Dispose();
            writing.Dispose();
            retrySpace.Dispose();
        }
    }
}
