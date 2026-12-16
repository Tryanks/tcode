using System.Buffers.Binary;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.Data.Sqlite;

namespace Tcode.Host;

internal sealed class LegacyReader(HostRuntime host, Action<JsonObject>? progress, CancellationToken cancel)
{
    private string Root => host.DataDirectory;

    internal void Load()
    {
        var relocation = new ProfileRelocation(Root, ProfilePaths.EarlierDirectory(Root));
        if (relocation.Pending)
        {
            progress?.Invoke(new() { ["state"] = "migrating", ["root"] = Root });
            relocation.Run((copied, size) => Report("relocating", 0, 0, copied, size), cancel);
        }

        cancel.ThrowIfCancellationRequested();
        var library = ProfilePaths.PrototypeFile(Root);
        var settings = Path.Combine(Root, "settings.json");
        host.Settings = HostSettings.Load(File.Exists(settings) ? ReadObject(settings) : null);
        if (host.Settings["providers"]?["claude"] is JsonObject builtin) MigrateClaudeHome(builtin);
        if (host.Settings["profiles"] is JsonObject profiles)
            foreach (var (_, profile) in profiles)
                if (profile is JsonObject card && (string?)card["kind"] == "claude_code") MigrateClaudeHome(card);
        if (!ProfileRelocation.HasData(Root) && library == null) return;
        progress?.Invoke(new() { ["state"] = "migrating", ["root"] = Root });
        Report("scanning", 0, 0);
        if (File.Exists(Path.Combine(Root, "tcode.db"))) LoadDatabase();
        else LoadFiles();
        var activity = Path.Combine(Root, "control_activity.json");
        if (File.Exists(activity))
        {
            using var file = File.OpenRead(activity);
            host.Extras["control_activity"] = JsonNode.Parse(file) as JsonArray
                ?? throw new InvalidDataException("Invalid control activity in " + activity);
        }
        if (library is not null) PrototypeReader.Import(host, library, cancel);
        Report("publishing", host.Sessions.Count, host.Sessions.Count);
    }

    private static void MigrateClaudeHome(JsonObject profile)
    {
        if ((string?)profile["home_path"] is not { Length: > 0 } home || !Path.IsPathFullyQualified(home)) return;
        string config = Path.Combine(home, ".claude");
        if (!Directory.Exists(config) || Path.Exists(Path.Combine(home, "projects"))) return;
        string seed = Path.Combine(home, ".claude.json");
        string target = Path.Combine(config, ".claude.json");
        if (File.Exists(seed) && !File.Exists(target))
        {
            try
            {
                if (new DirectoryInfo(config).LinkTarget != null || new FileInfo(seed).LinkTarget != null) return;
                string staging = $"{target}.{Guid.NewGuid():N}.tmp";
                try
                {
                    File.Copy(seed, staging);
                    if (!OperatingSystem.IsWindows()) File.SetUnixFileMode(staging, UnixFileMode.UserRead | UnixFileMode.UserWrite);
                    File.Move(staging, target);
                }
                finally { File.Delete(staging); }
            }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException)
            {
                Console.Error.WriteLine($"Cannot migrate the Claude Code configuration: {error.Message}");
                return;
            }
        }
        profile["home_path"] = config;
    }

    private void Report(string phase, int done, int total, long bytes = 0, long length = 0)
        => progress?.Invoke(new()
        {
            ["state"] = "progress", ["phase"] = phase, ["done"] = done, ["total"] = total,
            ["bytes"] = bytes, ["total_bytes"] = length
        });

    private static JsonObject ReadObject(string path)
    {
        using var stream = File.OpenRead(path);
        return JsonNode.Parse(stream) as JsonObject ?? throw new InvalidDataException($"Invalid file {path}.");
    }

    private void LoadFiles()
    {
        var file = Path.Combine(Root, "sessions.json");
        if (File.Exists(file))
        {
            JsonNode? index = JsonNode.Parse(File.ReadAllText(file));
            if (index is not (JsonArray or JsonObject)) throw new InvalidDataException("Invalid session index.");
            if (index is JsonObject obj && obj["projects"] is JsonArray projects)
                foreach (var project in projects.OfType<JsonObject>()) AddProject(project);
            foreach (var meta in (index as JsonArray ?? index["sessions"] as JsonArray ?? []).OfType<JsonObject>())
                AddSession(meta);
        }
        var logs = Directory.GetFiles(Root, "*.jsonl");
        for (int i = 0; i < logs.Length; i++)
        {
            var session = FindOrRecover(Path.GetFileNameWithoutExtension(logs[i]));
            foreach (var line in File.ReadLines(logs[i]))
            {
                cancel.ThrowIfCancellationRequested();
                if (!string.IsNullOrWhiteSpace(line))
                    session.Records.Add(LegacyCodec.ParseRecord(Encoding.UTF8.GetBytes(line)));
            }
            Report("importing", i + 1, logs.Length);
        }
    }

    private void AddProject(JsonObject project)
        => host.Projects.Add(project.Required("id"), (JsonObject)project.DeepClone());

    private void AddSession(JsonObject meta)
    {
        var id = meta.Required("id");
        if (meta["pending_fork"] is JsonValue value && value.TryGetValue<bool>(out var oldFork))
            meta["pending_fork"] = oldFork ? "tail" : null;
        host.Sessions.Add(id, new SessionState(id) { Meta = (JsonObject)meta.DeepClone() });
    }

    private SessionState FindOrRecover(string id)
    {
        if (host.Sessions.TryGetValue(id, out var cached)) return cached;
        long now = Wire.Now / 1000;
        var recovered = new SessionState(id)
        {
            Meta = new()
            {
                ["id"] = id, ["title"] = id, ["provider"] = "codex",
                ["created_at"] = now, ["updated_at"] = now, ["archived_at"] = now,
                ["pull_requests"] = new JsonArray(), ["option_selections"] = new JsonArray()
            },
            Extras = new() { ["recovered"] = true }
        };
        host.Sessions.Add(id, recovered);
        return recovered;
    }

    internal void AssignProjects()
    {
        foreach (var session in host.Sessions.Values)
        {
            if (session.Meta["pull_requests"] is JsonArray pulls)
                foreach (var stale in pulls.OfType<JsonObject>().Where(link => (string?)link["source"] == "created").ToArray())
                    pulls.Remove(stale);
            var known = session.ProjectId is { } key ? host.Projects.GetValueOrDefault(key) : null;
            if (session.Meta["cwd"] is not JsonValue raw || !raw.TryGetValue<string>(out var path) || string.IsNullOrWhiteSpace(path))
            {
                if (known?["root"] is JsonValue root && root.TryGetValue<string>(out var folder) && !string.IsNullOrWhiteSpace(folder))
                    session.Meta["cwd"] = folder;
                else
                {
                    // No project is known. Keep the history, but never run an old queue in the profile directory.
                    session.Meta["cwd"] = Path.Combine(Root, "managed", "unresolved", Guid.NewGuid().ToString("N"));
                    session.Extras["recovered"] = true;
                }
            }
            if (known != null) continue;
            var project = host.Projects.Values.FirstOrDefault(p => (string?)p["root"] == session.Cwd);
            if (project is null)
            {
                var id = Guid.NewGuid().ToString();
                var name = Path.GetFileName(Path.TrimEndingDirectorySeparator(session.Cwd));
                project = new()
                {
                    ["id"] = id, ["name"] = name.Length > 0 ? name : session.Cwd, ["root"] = session.Cwd,
                    ["created_at"] = (long?)session.Meta["created_at"] ?? Wire.Now / 1000
                };
                host.Projects.Add(id, project);
            }
            session.Meta["project_id"] = project.Required("id");
        }
    }

    internal static SqliteConnection ReadDatabase(string path)
    {
        var db = new SqliteConnection(new SqliteConnectionStringBuilder
        {
            DataSource = path, Mode = SqliteOpenMode.ReadOnly, Pooling = false
        }.ToString());
        db.Open();
        return db;
    }

    private void LoadTransfers(SqliteConnection db)
    {
        using var command = db.CreateCommand();
        command.CommandText = "SELECT name FROM sqlite_schema WHERE type='table'";
        HashSet<string> tables = [];
        using (var schema = command.ExecuteReader())
            while (schema.Read()) tables.Add(schema.GetString(0));
        foreach (var (table, query) in new[]
        {
            ("project_moves", "SELECT id, body FROM project_moves"),
            ("moves_in", "SELECT id, project_id FROM moves_in"),
            ("moved_threads", "SELECT id, machine FROM moved_threads")
        })
        {
            if (!tables.Contains(table)) continue;
            command.CommandText = query;
            using var rows = command.ExecuteReader();
            var transfers = new JsonObject();
            while (rows.Read())
            {
                cancel.ThrowIfCancellationRequested();
                transfers[rows.GetString(0)] = table == "project_moves"
                    ? JsonNode.Parse(rows.GetFieldValue<byte[]>(1))?.AsObject() ?? throw new InvalidDataException(table)
                    : rows.GetString(1);
            }
            host.Extras[table] = transfers;
        }
    }

    internal sealed record Source(int Count, byte[] Fingerprint);

    internal Dictionary<string, Source> Sources { get; } = new(StringComparer.Ordinal);

    private void LoadIndex(SqliteConnection db, int version)
    {
        using var command = db.CreateCommand();
        foreach (var table in new[] { "projects", "sessions" })
        {
            command.CommandText = table == "projects" ? "SELECT body FROM projects" : "SELECT body FROM sessions";
            using var reader = command.ExecuteReader();
            while (reader.Read())
            {
                cancel.ThrowIfCancellationRequested();
                var body = JsonNode.Parse(reader.GetFieldValue<byte[]>(0))?.AsObject() ?? throw new InvalidDataException(table);
                if (table == "projects") AddProject(body); else AddSession(body);
            }
        }
        LoadTransfers(db);
        if (version == 1) return;
        command.CommandText = "SELECT path FROM kept_worktrees";
        using (var kept = command.ExecuteReader())
        {
            var paths = new JsonArray();
            while (kept.Read()) paths.Add(kept.GetString(0));
            host.Extras["kept_worktrees"] = paths;
        }
    }

    internal void Resume(IReadOnlyDictionary<string, Source> pending)
    {
        if (pending.Count == 0) return;
        LoadDatabase(pending);
        foreach (var (id, expected) in pending)
            if (!Sources.TryGetValue(id, out var actual) || expected.Count != actual.Count ||
                !expected.Fingerprint.AsSpan().SequenceEqual(actual.Fingerprint))
                throw new InvalidDataException($"The source history for {id} changed during migration. Restore the original Tcode database before reopening this profile.");
    }

    private void LoadDatabase(IReadOnlyDictionary<string, Source>? pending = null)
    {
        using var db = ReadDatabase(Path.Combine(Root, "tcode.db"));
        using var command = db.CreateCommand();
        command.CommandText = "PRAGMA user_version";
        var version = Convert.ToInt32(command.ExecuteScalar());
        if (version is not (1 or 3)) throw new InvalidDataException($"Unsupported Tcode database schema {version}.");
        if (pending == null) LoadIndex(db, version);
        using var digest = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        if (version == 1)
        {
            command.CommandText = "SELECT session_id, line FROM events ORDER BY session_id, position";
            using var reader = command.ExecuteReader();
            SessionState? current = null;
            while (reader.Read())
            {
                cancel.ThrowIfCancellationRequested();
                var id = reader.GetString(0);
                if (pending != null && !pending.ContainsKey(id)) continue;
                if (current?.Id != id)
                {
                    if (current != null) RecordSource(current);
                    current = FindOrRecover(id);
                }
                var line = reader.GetFieldValue<byte[]>(1);
                Hash(current.Records.Count, line);
                current.Records.Add(LegacyCodec.ParseRecord(line));
            }
            if (current != null) RecordSource(current);
            return;
        }

        using var codec = Dictionaries(db);
        var threads = new List<(long Key, string Id, string? OldId, long Start, long End)>();
        command.CommandText = "SELECT key,id,old_id,moved,old_end FROM threads ORDER BY key";
        using (var index = command.ExecuteReader())
            while (index.Read())
            {
                var id = index.GetString(1);
                if (pending != null && !pending.ContainsKey(id)) continue;
                threads.Add((index.GetInt64(0), id, index.IsDBNull(2) ? null : index.GetString(2),
                    index.GetInt64(3), index.GetInt64(4)));
            }

        using var earlier = threads.Any(t => t.OldId != null && t.End > t.Start)
            ? ReadDatabase(Path.Combine(Root, "tcode.db.v1")) : null;
        int done = 0;
        foreach (var thread in threads)
        {
            var restored = new SortedDictionary<long, JsonObject>();
            var session = FindOrRecover(thread.Id);
            if (earlier != null && thread.OldId != null && thread.End > thread.Start)
            {
                using var old = earlier.CreateCommand();
                old.CommandText = """
                    SELECT position,line FROM events
                    WHERE session_id=$id AND position >= $start AND position < $end ORDER BY position
                    """;
                old.Parameters.AddWithValue("$id", thread.OldId);
                old.Parameters.AddWithValue("$start", thread.Start);
                old.Parameters.AddWithValue("$end", thread.End);
                using var previous = old.ExecuteReader();
                while (previous.Read())
                {
                    cancel.ThrowIfCancellationRequested();
                    var position = previous.GetInt64(0);
                    var line = previous.GetFieldValue<byte[]>(1);
                    Hash(position, line);
                    restored.Add(position, LegacyCodec.ParseRecord(line));
                }
            }
            command.Parameters.Clear();
            command.CommandText = "SELECT key,line FROM events WHERE key >= $first AND key < $end ORDER BY key";
            var first = thread.Key << 32;
            command.Parameters.AddWithValue("$first", first);
            command.Parameters.AddWithValue("$end", checked(first + (1L << 32)));
            using var rows = command.ExecuteReader();
            while (rows.Read())
            {
                cancel.ThrowIfCancellationRequested();
                var position = rows.GetInt64(0) - first;
                var line = rows.GetFieldValue<byte[]>(1);
                Hash(position, line);
                restored[position] = codec.Restore(line);
            }
            session.Records.AddRange(restored.Values);
            RecordSource(session);
            Report("importing", ++done, threads.Count);
        }

        void Hash(long position, byte[] line)
        {
            Span<byte> header = stackalloc byte[12];
            BinaryPrimitives.WriteInt64LittleEndian(header, position);
            BinaryPrimitives.WriteInt32LittleEndian(header[8..], line.Length);
            digest.AppendData(header);
            digest.AppendData(line);
        }

        void RecordSource(SessionState session)
        {
            if (session.Records.Count > 0)
                Sources.Add(session.Id, new(session.Records.Count, digest.GetHashAndReset()));
        }
    }

    private LegacyCodec Dictionaries(SqliteConnection db)
    {
        using var query = db.CreateCommand();
        query.CommandText = "SELECT id,dict FROM codec_dicts";
        using var dictionaries = query.ExecuteReader();
        var codec = new LegacyCodec(Root);
        while (dictionaries.Read()) codec.AddDictionary(checked((uint)dictionaries.GetInt64(0)), dictionaries.GetFieldValue<byte[]>(1));
        return codec;
    }

    internal void Repair()
    {
        var missing = host.Sessions.Values.Where(s => s.Records.Any(r => r["missing_blobs"] != null || r["recovery"] != null)).ToArray();
        if (missing.Length == 0) return;
        var sourceFile = Path.Combine(Root, "tcode.db");
        using var db = File.Exists(sourceFile) ? ReadDatabase(sourceFile) : null;
        using var codec = db == null ? null : Dictionaries(db);
        foreach (var session in missing)
        {
            for (int row = 0; row < session.Records.Count; row++)
            {
                var record = session.Records[row];
                if (record["recovery"] is JsonValue encoded && codec != null &&
                    encoded.TryGetValue<string>(out var bytes))
                {
                    try
                    {
                        var updated = codec.Restore(Convert.FromBase64String(bytes));
                        if (updated["recovery"] == null) session.Records[row] = updated;
                    }
                    catch (FormatException) { }
                }
                else if (record["missing_blobs"] != null && record["recovery"] == null) PrototypeReader.Repair(record);
            }
        }
    }
}
