using System.Text.Json.Nodes;

namespace Tcode.Host;

internal static class PrototypeReader
{
    internal static void Import(HostRuntime host, string file, CancellationToken cancel)
    {
        using var stream = File.OpenRead(file);
        var library = JsonNode.Parse(stream) as JsonObject ?? throw new InvalidDataException("Invalid Tcode library.");
        if (library["Threads"] is not JsonArray threads || library["Projects"] is not JsonArray folders)
            throw new InvalidDataException("The library has no thread or project list.");
        var root = Path.GetFullPath(file) + ".images";
        foreach (var path in folders) if (path != null) Project(path.GetValue<string>());
        foreach (var profile in (library["Profiles"] as JsonArray ?? []).OfType<JsonObject>())
        {
            var provider = Provider(profile.Required("Provider"));
            var name = ProviderCapabilities.Key(provider);
            var profiles = host.Settings["providers"]!.AsObject();
            var settings = (profiles[name] ??= new JsonObject()).AsObject();
            if ((string?)profile["Executable"] is { Length: > 0 } program)
                settings["binary_path"] ??= program;
            if (profile["Arguments"] is JsonArray arguments)
            {
                static string Quote(string arg) => "\"" + arg.Replace("\\", "\\\\").Replace("\"", "\\\"") + "\"";
                settings["launch_args"] ??= string.Join(" ", arguments.Select(arg => Quote(arg!.GetValue<string>())));
            }
            if (provider == "acp" && settings["binary_path"] is { } command)
            {
                host.Settings["acp_agents"]!["library"] ??= new JsonObject
                {
                    ["id"] = "library", ["name"] = "Custom ACP",
                    ["launch"] = new JsonObject
                    {
                        ["kind"] = "custom", ["env"] = new JsonArray(), ["command"] = command.DeepClone(),
                        ["args"] = profile["Arguments"]?.DeepClone() ?? new JsonArray()
                    }
                };
            }
        }
        foreach (var row in threads.OfType<JsonObject>())
        {
            cancel.ThrowIfCancellationRequested();
            var id = Guid.Parse(row.Required("Id")).ToString();
            if (host.Sessions.ContainsKey(id)) continue;
            var path = row.Required("Directory");
            var profile = row["Agent"]?.AsObject() ?? throw new InvalidDataException($"No agent in {id}.");
            var provider = Provider(profile.Required("Provider"));
            var stamp = row["Updated"]?.GetValue<DateTimeOffset>() ?? DateTimeOffset.UtcNow;
            long updated = stamp.ToUnixTimeSeconds();
            var session = new SessionState(id);
            session.Meta = new()
            {
                ["id"] = id, ["project_id"] = Project(path), ["cwd"] = path, ["provider"] = provider,
                ["title"] = row["Title"]?.DeepClone() ?? "", ["model"] = profile["Model"]?.DeepClone(),
                ["created_at"] = updated, ["updated_at"] = updated,
                ["pull_requests"] = new JsonArray(), ["option_selections"] = new JsonArray()
            };
            if (provider == "acp") session.Meta["acp_agent_id"] = "library";
            if (row["Archived"]?.GetValue<bool>() is true) session.Meta["archived_at"] = updated;
            if (row["Pinned"]?.GetValue<bool>() is true) session.Meta["pinned_at"] = updated;
            long now = stamp.ToUnixTimeMilliseconds();
            void Append(string kind, JsonObject fields)
            {
                fields["type"] = kind;
                session.Records.Add(new JsonObject { ["ts"] = now, ["event"] = fields });
            }
            if ((string?)row["Session"] is { Length: > 0 } resume)
            {
                var cursor = new JsonObject { [provider == "codex" ? "thread_id" : "session_id"] = resume };
                session.Meta["resume_cursor"] = cursor.DeepClone();
                Append("session_started", new()
                {
                    ["provider_session_id"] = resume, ["resume"] = cursor,
                    ["model"] = profile["Model"]?.DeepClone()
                });
            }
            string? turn = null;
            foreach (var msg in (row["Messages"] as JsonArray ?? []).OfType<JsonObject>())
            {
                var role = msg.Required("Role");
                var item = msg.Required("Id");
                if (role == "user" || turn == null)
                {
                    if (turn != null) Finish("completed");
                    turn = "library-" + item;
                    Append("turn_started", new() { ["turn_id"] = turn });
                }
                var text = (string?)msg["Text"] ?? "";
                JsonObject content = role switch
                {
                    "user" => new() { ["kind"] = "user_message", ["text"] = text },
                    "assistant" => new() { ["kind"] = "assistant_message", ["text"] = text },
                    "thinking" => new() { ["kind"] = "reasoning", ["text"] = text },
                    _ => new() { ["kind"] = "other", ["provider_kind"] = role, ["summary"] = text }
                };
                Append("item_completed", new() { ["id"] = item, ["content"] = content });
                var paths = Images(root, msg);
                if (paths.Count > 0) content["attachments"] = paths;
                if (msg["Images"] is JsonArray pictures)
                {
                    for (int n = 0; n < pictures.Count; n++)
                    {
                        var reference = pictures[n]!.AsObject();
                        var pathName = paths[n]!.GetValue<string>();
                        var hash = reference.Required("hash");
                        if (LegacyCodec.ReadBlob(pathName, hash) != null) continue;
                        var stored = session.Records[^1];
                        (stored["missing_blobs"] ??= new JsonArray()).AsArray().Add(hash);
                    }
                }
            }
            void Finish(string status) => Append("turn_completed", new()
            {
                ["turn_id"] = turn, ["status"] = status, ["usage"] = null
            });
            if (turn != null) Finish(row["Interrupted"]?.GetValue<bool>() == true ? "interrupted" : "completed");
            var queue = new JsonArray();
            foreach (var msg in (row["Queue"] as JsonArray ?? []).OfType<JsonObject>())
                queue.Add(new JsonObject
                {
                    ["id"] = (long)queue.Count + 1, ["text"] = (string?)msg["Text"] ?? "", ["origin"] = "human",
                    ["attachments"] = Images(root, msg), ["delivery_key"] = msg["Id"]?.DeepClone()
                });
            if (queue.Count > 0)
            {
                session.Extras["queue"] = queue;
                session.Extras["queue_held"] = true;
            }
            host.Sessions.Add(id, session);
        }

        string Project(string path)
        {
            var project = host.Projects.Values.FirstOrDefault(p => (string?)p["root"] == path);
            if (project != null) return project.Required("id");
            var id = Guid.NewGuid().ToString();
            host.Projects.Add(id, new()
            {
                ["id"] = id, ["root"] = path, ["name"] = Path.GetFileName(Path.TrimEndingDirectorySeparator(path)),
                ["created_at"] = Wire.Now / 1000
            });
            return id;
        }
    }

    private static JsonArray Images(string dir, JsonObject msg)
    {
        var paths = new JsonArray();
        foreach (var image in (msg["Images"] as JsonArray ?? []).OfType<JsonObject>())
        {
            var hash = image.Required("hash");
            if (hash.Length != 64 || !hash.All(char.IsAsciiHexDigit))
                throw new InvalidDataException("Invalid library image reference.");
            paths.Add(Path.Combine(dir, hash));
        }
        return paths;
    }

    internal static void Repair(JsonObject record)
    {
        if (record["event"]?["content"]?["attachments"] is not JsonArray paths) return;
        if (paths.OfType<JsonValue>().All(item =>
            LegacyCodec.ReadBlob(item.GetValue<string>(), Path.GetFileName(item.GetValue<string>())) is not null))
            record.Remove("missing_blobs");
    }

    private static string Provider(string profile) => profile switch
    {
        "Claude" => "claude_code", "OpenCode" => "open_code", _ => profile.ToLowerInvariant()
    };
}
