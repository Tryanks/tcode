using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.Data.Sqlite;

namespace Tcode.Host;

internal sealed class LegacyReader(HostRuntime host, Action<JsonObject>? progress, CancellationToken cancel)
{
    private string Root => host.DataDirectory;
    private static readonly string[] ProfileFiles = ["tcode.db", "sessions.json", "settings.json", "secrets.json", "device.json", "control_activity.json"];

    internal void Load()
    {
        string? previous = ProfilePaths.EarlierDirectory(Root);
        if (previous is not null && !Path.GetFullPath(previous).Equals(Root, StringComparison.Ordinal)
            && HasData(previous) && !HasData(Root))
        {
            using var ownership = ProfilePaths.Own(previous);
            Relocate(previous);
        }

        cancel.ThrowIfCancellationRequested();
        var library = ProfilePaths.PrototypeFile(Root);
        var settings = Path.Combine(Root, "settings.json");
        host.Settings = HostSettings.Load(File.Exists(settings) ? ReadObject(settings) : null);
        if (!HasData(Root) && library == null) return;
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

    private static bool HasData(string path) => Directory.Exists(path) &&
        (ProfileFiles.Any(file => File.Exists(Path.Combine(path, file))) || Directory.EnumerateFiles(path, "*.jsonl").Any());

    private void Relocate(string previous)
    {
        progress?.Invoke(new() { ["state"] = "migrating", ["root"] = Root });
        var stage = Path.Combine(Root, ".relocating");
        ProfilePaths.CreatePrivateDirectory(stage);
        var files = new DirectoryInfo(previous).EnumerateFiles("*", new EnumerationOptions
        {
            IgnoreInaccessible = false, RecurseSubdirectories = true, AttributesToSkip = FileAttributes.ReparsePoint
        }).Where(f => f.Name != "tcode.lock").ToArray();
        long size = files.Sum(f => f.Length), copied = 0;
        foreach (var source in files)
        {
            cancel.ThrowIfCancellationRequested();
            var name = Path.GetRelativePath(previous, source.FullName);
            if (name.StartsWith("managed" + Path.DirectorySeparatorChar, StringComparison.Ordinal)) continue;
            var staged = Path.Combine(stage, name);
            ProfilePaths.CreatePrivateDirectory(Path.GetDirectoryName(staged)!);
            File.Copy(source.FullName, staged, overwrite: true);
            copied += source.Length;
            Report("relocating", 0, 0, copied, size);
        }
        foreach (var item in new DirectoryInfo(stage).EnumerateFileSystemInfos().OrderBy(f => f.Name == "tcode.db"))
        {
            var target = Path.Combine(Root, item.Name);
            if (item is DirectoryInfo folder) folder.MoveTo(target);
            else File.Move(item.FullName, target);
        }
        Directory.Delete(stage);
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

    private void LoadDatabase()
    {
        using var db = ReadDatabase(Path.Combine(Root, "tcode.db"));
        using var command = db.CreateCommand();
        command.CommandText = "PRAGMA user_version";
        var version = Convert.ToInt32(command.ExecuteScalar());
        if (version is not (1 or 3)) throw new InvalidDataException($"Unsupported Tcode database schema {version}.");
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
        if (version == 1)
        {
            command.CommandText = "SELECT session_id, line FROM events ORDER BY session_id, position";
            using var reader = command.ExecuteReader();
            while (reader.Read())
            {
                cancel.ThrowIfCancellationRequested();
                FindOrRecover(reader.GetString(0)).Records.Add(LegacyCodec.ParseRecord(reader.GetFieldValue<byte[]>(1)));
            }
            return;
        }

        using var codec = Dictionaries(db);
        command.CommandText = "SELECT path FROM kept_worktrees";
        using (var kept = command.ExecuteReader())
        {
            var paths = new JsonArray();
            while (kept.Read()) paths.Add(kept.GetString(0));
            host.Extras["kept_worktrees"] = paths;
        }

        var threads = new List<(long Key, string Id, string? OldId, long Start, long End)>();
        command.CommandText = "SELECT key,id,old_id,moved,old_end FROM threads ORDER BY key";
        using (var index = command.ExecuteReader())
            while (index.Read())
                threads.Add((index.GetInt64(0), index.GetString(1), index.IsDBNull(2) ? null : index.GetString(2),
                    index.GetInt64(3), index.GetInt64(4)));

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
                    restored.Add(previous.GetInt64(0), LegacyCodec.ParseRecord(previous.GetFieldValue<byte[]>(1)));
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
                var encoded = rows.GetFieldValue<byte[]>(1);
                restored[position] = codec.Decode(encoded, out bool missing);
                if (missing) restored[position]["recovery"] = Convert.ToBase64String(encoded);
            }
            session.Records.AddRange(restored.Values);
            Report("importing", ++done, threads.Count);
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
        var missing = host.Sessions.Values.Where(s => s.Records.Any(r => r["missing_blobs"] != null)).ToArray();
        if (missing.Length == 0) return;
        var sourceFile = Path.Combine(Root, "tcode.db");
        using var db = File.Exists(sourceFile) ? ReadDatabase(sourceFile) : null;
        using var codec = db == null ? null : Dictionaries(db);
        foreach (var session in missing)
        {
            for (int row = 0; row < session.Records.Count; row++)
            {
                var record = session.Records[row];
                if (record["missing_blobs"] is null) continue;
                if (record["recovery"] is { } encoded && codec != null)
                {
                    var updated = codec.Decode(Convert.FromBase64String(encoded.GetValue<string>()), out bool damaged);
                    if (!damaged) session.Records[row] = updated;
                }
                else PrototypeReader.Repair(record);
            }
        }
    }
}
