using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using Microsoft.Data.Sqlite;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ProfileStoreTests
{
    [TestMethod]
    public async Task ClearingDraftTextRemovesTheStoredRowUnlessTheDraftStillHasWork()
    {
        using var profile = new TemporaryProfile();
        string cwd = Directory.CreateDirectory(Path.Combine(profile.Root, "notes")).FullName;
        string cleared, scheduled;
        await using (var first = await ApplicationHost.OpenAsync(profile.Root))
        {
            Task<JsonObject> Command(string op, JsonObject data) => first.InvokeAsync(HostPeer.Local, "command", op, data);
            string project = (await Command("create_project", new() { ["root"] = cwd })).Required("content");
            async Task<string> Draft(string text)
            {
                string id = (await Command("start_draft", new() { ["project_id"] = project })).Required("content");
                await Command("set_draft_text", new() { ["session_id"] = id, ["text"] = text });
                return id;
            }
            cleared = await Draft("北駅");
            scheduled = await Draft("To send");
        }
        await using (var second = await ApplicationHost.OpenAsync(profile.Root))
        {
            Assert.AreEqual("北駅", second.Session(cleared).Meta.Required("draft_text"));
            await second.InvokeAsync(HostPeer.Local, "command", "set_draft_workspace", new()
            {
                ["session_id"] = scheduled, ["mode"] = new JsonObject { ["kind"] = "new_worktree", ["base"] = "main" }
            });
            await second.InvokeAsync(HostPeer.Local, "command", "schedule_turn", new()
            {
                ["session_id"] = scheduled, ["text"] = "Later", ["attachment_paths"] = new JsonArray(),
                ["due"] = new JsonObject { ["after_secs"] = 3600 }
            });
            foreach (string id in new[] { cleared, scheduled })
                await second.InvokeAsync(HostPeer.Local, "command", "set_draft_text", new() { ["session_id"] = id, ["text"] = " " });
            Assert.IsTrue(second.Sessions.ContainsKey(cleared));
        }
        await using var third = await ApplicationHost.OpenAsync(profile.Root);
        Assert.IsFalse(third.Sessions.ContainsKey(cleared));
        Assert.AreEqual("Later", third.Session(scheduled).Extras["queue"]?[0]?["text"]?.ToString());
    }

    [TestMethod]
    public async Task ARedundantParentPathFromAnEarlierDesktopRemainsOpenable()
    {
        using var profile = new TemporaryProfile();
        var folder = Directory.CreateDirectory(Path.Combine(profile.Root, "work")).FullName;
        var path = Path.Combine(folder, "..", "work");
        var snapshot = new JsonObject
        {
            ["projects"] = new JsonArray(new JsonObject { ["id"] = "repo", ["root"] = path, ["name"] = "Open" }),
            ["sessions"] = new JsonArray(new JsonObject
            {
                ["id"] = "note", ["project_id"] = "repo", ["provider"] = "codex", ["cwd"] = path, ["title"] = "Migration"
            })
        };
        await File.WriteAllTextAsync(Path.Combine(profile.Root, "sessions.json"), snapshot.ToJsonString());
        await using var host = await ApplicationHost.OpenAsync(profile.Root);
        Assert.AreEqual(folder, host.Sessions["note"].Cwd);
        Assert.AreEqual(folder, host.Projects["repo"].Required("root"));
        var permission = new WorkspaceAccess(host, new HostPeer("space", SpaceId: "team", ProjectIds: new HashSet<string> { "repo" }));
        Assert.AreEqual(WorkspaceAccess.RealPath(folder), permission.Workspace(host.Sessions["note"].Cwd));
    }

    private const string RecordedToolEvent =
        "AgMUAAHaD6xd+ZLc7BwgfY9j/Dd7UbZpHPmavyGgz2KaYA0+E2BjNmAotS/9YPYG1QUAIskeH1CFWAcIJVaJ75JDbJ1+kgENMeOG1cHeoIAgY2ZfYQ+BmRwHgygMIVmYBemJmKsUHjmRuFk9Dg4SL/W20SH94RZlc0cVHLpCm8l4SNl7hm35Vo0poeNDjR1jJym3Fu2ew95rtVaNVe8z2J6T2nutNnsY0Btps+0O8I0CFgBdhZg7gywY3sBBQgXQeq77GWDpHCjfWULamevqvILz1vwhJm6pbQiBgwltECX0MwAI5CoiMYNgg1kG";

    private static SqliteConnection Database(string path)
    {
        var db = new SqliteConnection(new SqliteConnectionStringBuilder { DataSource = path, Pooling = false }.ToString());
        db.Open();
        return db;
    }

    private static string MixedDatabase(string root)
    {
        var path = Path.Combine(root, "tcode.db");
        using var current = Database(path);
        using var create = current.CreateCommand();
        create.CommandText = """
            PRAGMA user_version=3;
            CREATE TABLE projects(id TEXT PRIMARY KEY, body BLOB NOT NULL);
            CREATE TABLE sessions(id TEXT PRIMARY KEY, body BLOB NOT NULL);
            CREATE TABLE threads(key INTEGER PRIMARY KEY, id TEXT, old_id TEXT, old_end INTEGER, moved INTEGER);
            CREATE TABLE events(key INTEGER PRIMARY KEY, line BLOB NOT NULL);
            CREATE TABLE codec_dicts(id INTEGER PRIMARY KEY, dict BLOB NOT NULL);
            CREATE TABLE kept_worktrees(path TEXT PRIMARY KEY);
            CREATE TABLE project_moves(id TEXT PRIMARY KEY, body BLOB);
            CREATE TABLE moves_in(id TEXT PRIMARY KEY, project_id TEXT);
            CREATE TABLE moved_threads(id TEXT PRIMARY KEY, machine TEXT);
            INSERT INTO project_moves VALUES('transfer', CAST('{"id":"transfer","project":"workspace"}' AS BLOB));
            INSERT INTO moves_in VALUES('received','destination');
            INSERT INTO moved_threads VALUES('moved','machine');
            INSERT INTO sessions VALUES('thread',CAST('{"id":"thread","title":"Notebook","provider":"codex","cwd":"/repo"}' AS BLOB));
            INSERT INTO threads VALUES(5,'thread','previous',3,0);
            INSERT INTO events VALUES((5 << 32) + 2,$blob);
            """;
        create.Parameters.AddWithValue("$blob", Convert.FromBase64String(RecordedToolEvent));
        create.ExecuteNonQuery();
        using var previous = Database(path + ".v1");
        using var old = previous.CreateCommand();
        old.CommandText = """
            PRAGMA user_version=1;
            CREATE TABLE events(session_id TEXT, position INTEGER, line BLOB NOT NULL);
            INSERT INTO events VALUES('previous',0,CAST('{"type":"turn_started","turn_id":"first"}' AS BLOB));
            INSERT INTO events VALUES('previous',1,CAST('{"type":"item_completed","id":"user-a","content":{"kind":"user_message","text":"测试带图的历史记录"}}' AS BLOB));
            INSERT INTO events VALUES('previous',2,CAST('{"type":"error","message":"superseded"}' AS BLOB));
            """;
        old.ExecuteNonQuery();
        return path;
    }

    [TestMethod]
    public async Task UpgradeBridgesUnfinishedDatabaseMigrationAndRecoversRestoredImage()
    {
        using var profile = new TemporaryProfile();
        var original = MixedDatabase(profile.Root);
        var hash = SHA256.HashData(File.ReadAllBytes(original));
        var export = new JsonObject { ["session_id"] = "thread", ["format"] = "jsonl" };
        await using (var host = new HostRuntime(profile.Root))
        {
            await ProfileStore.OpenAsync(host);
            host.Register(new HistoryModule());
            Assert.AreEqual(3, host.Session("thread").Records.Count);
            Assert.AreEqual("workspace", (string?)host.Extras["project_moves"]?["transfer"]?["project"]);
            Assert.AreEqual("destination", (string?)host.Extras["moves_in"]?["received"]);
            Assert.AreEqual("machine", (string?)host.Extras["moved_threads"]?["moved"]);
            var error = await Assert.ThrowsAsync<ProtocolException>(() =>
                host.InvokeAsync(HostPeer.Local, "query", "render_thread_export", export));
            Assert.AreEqual("missing_attachment", error.Code);
        }
        byte[] picture = Enumerable.Range(0, 8960).Select(i => (byte)i).ToArray();
        var name = Convert.ToHexStringLower(SHA256.HashData(picture));
        var attachment = Path.Combine(profile.Root, "blobs", "sha256", name[..2]);
        Directory.CreateDirectory(attachment);
        File.WriteAllBytes(Path.Combine(attachment, name[2..]), picture);
        await using (var host = new HostRuntime(profile.Root))
        {
            await ProfileStore.OpenAsync(host);
            host.Register(new HistoryModule());
            var snapshot = await host.InvokeAsync(HostPeer.Local, "subscribe", "session_events", new() { ["session_id"] = "thread" });
            var records = snapshot["content"]!["records"]!;
            Assert.AreEqual("测试带图的历史记录", (string?)records[1]!["event"]!["content"]!["text"]);
            Assert.AreEqual("", (string?)records[2]!["event"]!["content"]!["image_reads"]![0]!["data_base64"]);
            var image = await host.InvokeAsync(HostPeer.Local, "query", "read_item_image", new()
            {
                ["session_id"] = "thread", ["item_id"] = "tool", ["image_index"] = 0
            });
            CollectionAssert.AreEqual(picture, Convert.FromBase64String((string)image["content"]!));
            var result = await host.InvokeAsync(HostPeer.Local, "query", "render_thread_export", export);
            var text = Encoding.UTF8.GetString(Convert.FromBase64String((string)result["content"]!["bytes"]!));
            var exported = JsonNode.Parse(text.Split('\n', StringSplitOptions.RemoveEmptyEntries)[^1])!;
            CollectionAssert.AreEqual(picture, Convert.FromBase64String(
                (string)exported["event"]!["content"]!["image_reads"]![0]!["data_base64"]!));
            Assert.IsFalse(text.Contains("superseded"));
        }
        CollectionAssert.AreEqual(hash, SHA256.HashData(File.ReadAllBytes(original)));
    }

    [TestMethod]
    public async Task ATornLegacyRecordCanBeInspectedWithoutDiscardingTheRestOfTheUpgrade()
    {
        using var profile = new TemporaryProfile();
        var source = MixedDatabase(profile.Root);
        using (var db = Database(source))
        using (var command = db.CreateCommand())
        {
            command.CommandText = """
                INSERT INTO events VALUES((5 << 32) + 3, x'0201');
                INSERT INTO events VALUES((5 << 32) + 4, CAST(x'0200000000' || '{"type":"turn_completed","status":"completed"}' AS BLOB));
                """;
            command.ExecuteNonQuery();
        }
        var original = SHA256.HashData(File.ReadAllBytes(source));
        for (int pass = 0; pass < 2; pass++)
        {
            await using var host = new HostRuntime(profile.Root);
            await ProfileStore.OpenAsync(host);
            var records = host.Session("thread").Records;
            Assert.AreEqual("测试带图的历史记录", (string?)records[1]["event"]!["content"]!["text"]);
            Assert.AreEqual("unreadable_record", (string?)records[3]["event"]!["type"]);
            Assert.AreEqual("AgE=", (string?)records[3]["recovery"]);
            Assert.AreEqual("turn_completed", (string?)records[4]["event"]!["type"]);
        }
        CollectionAssert.AreEqual(original, SHA256.HashData(File.ReadAllBytes(source)));
    }

    [TestMethod]
    public async Task CompactionAcrossFlushesRetainsPositionsUncoveredOutputAndLateTurnChanges()
    {
        using var profile = new TemporaryProfile();
        var path = Path.Combine(profile.Root, "notes.jsonl");
        File.WriteAllText(path, """
            {"ts":1,"event":{"type":"turn_started","turn_id":"a"}}
            {"ts":2,"event":{"type":"delta","item_id":"first","kind":"assistant_text","text":"前"}}
            {"ts":3,"event":{"type":"item_completed","id":"first","content":{"kind":"assistant_message","text":"前文"}}}
            {"ts":4,"event":{"type":"turn_changes_updated","turn_id":"a","changes":[{"path":"one","diff":"old"}]}}
            {"ts":5,"event":{"type":"turn_completed","status":"completed"}}
            """);
        await using (var host = await ApplicationHost.OpenAsync(profile.Root))
        {
            var thread = host.Session("notes");
            void Append(AgentKind kind, string json) => host.Append(thread, new(kind, JsonNode.Parse(json)!.AsObject()),
                timestamp: 1 + thread.Records.Count);
            await host.OnHostAsync(() =>
            {
                Append(AgentKind.TurnStarted, """{"turn_id":"b"}""");
                Append(AgentKind.Delta, """{"item_id":"work","kind":"command_output","text":"full output"}""");
                Append(AgentKind.Delta, """{"item_id":"reply","kind":"assistant_text","text":"first "}""");
                Append(AgentKind.TurnChangesUpdated, """{"turn_id":"b","changes":[{"path":"one","diff":"other"}]}""");
                Append(AgentKind.Delta, """{"item_id":"reply","kind":"assistant_text","text":"part"}""");
            });
            await host.Persistence!.FlushAsync(default);
            await host.OnHostAsync(() =>
            {
                Append(AgentKind.ItemCompleted, """{"id":"work","content":{"kind":"command_execution","command":"build","status":"completed","output":"full"}}""");
                Append(AgentKind.ItemCompleted, """{"id":"reply","content":{"kind":"assistant_message","text":"first part!"}}""");
                Append(AgentKind.TurnChangesUpdated, """{"turn_id":"a","changes":[{"path":"one","diff":"final"}]}""");
                Append(AgentKind.TurnCompleted, """{"status":"completed"}""");
            });
        }
        await using var restored = new HostRuntime(profile.Root);
        await ProfileStore.OpenAsync(restored);
        var log = restored.Session("notes").Records;
        CollectionAssert.AreEqual(Enumerable.Range(1, 14).ToArray(), log.Select(r => (int)r["ts"]!).ToArray());
        foreach (int row in new[] { 1, 7, 9 }) Assert.AreEqual("", (string?)log[row]["event"]!["text"]);
        Assert.AreEqual("full output", (string?)log[6]["event"]!["text"]);
        Assert.IsNull(log[3]["event"]!["changes"]![0]!["diff"]);
        Assert.AreEqual("one", (string?)log[3]["event"]!["changes"]![0]!["path"]);
        var timeline = SessionTimeline.Fold(log);
        Assert.AreEqual("前文", (string?)timeline.Last("first")!.Content["text"]);
        Assert.AreEqual(8L, timeline.Last("reply")!.StartedAt);
        Assert.AreEqual("first part!", (string?)timeline.Last("reply")!.Content["text"]);
        Assert.AreEqual("full output", (string?)timeline.Last("work")!.Content["output"]);
        Assert.AreEqual("final", (string?)timeline.Turns[0].Changes!["changes"]![0]!["diff"]);
        Assert.AreEqual("other", (string?)timeline.Turns[1].Changes!["changes"]![0]!["diff"]);
    }

    [TestMethod]
    public async Task ExportRequiresACommittedLogAndRecognizesCompletionWithoutATimestamp()
    {
        using var profile = new TemporaryProfile();
        File.WriteAllText(Path.Combine(profile.Root, "notes.jsonl"), """
            {"type":"item_completed","id":"question","content":{"kind":"user_message","text":"Lyon","attachments":["/ticket.png"]}}
            {"type":"turn_completed","status":"completed"}
            """);
        await using var host = new HostRuntime(profile.Root);
        await ProfileStore.OpenAsync(host);
        host.Register(new HistoryModule());
        using var connection = Database(Path.Combine(profile.Root, "managed", "profile.sqlite3"));
        using var sql = connection.CreateCommand();
        sql.CommandText = "CREATE TRIGGER full BEFORE INSERT ON history BEGIN SELECT RAISE(FAIL,'full'); END";
        sql.ExecuteNonQuery();
        await host.OnHostAsync(() => host.Append(host.Session("notes"), new(AgentKind.ItemCompleted, new()
        {
            ["id"] = "more", ["content"] = new JsonObject { ["kind"] = "user_message", ["text"] = "Marseille" }
        })));
        Task<JsonObject> Export(string format) => host.InvokeAsync(HostPeer.Local, "query", "render_thread_export",
            new() { ["session_id"] = "notes", ["format"] = format });
        try
        {
            var error = await Assert.ThrowsAsync<ProtocolException>(() => Export("jsonl"));
            Assert.AreEqual("store_flush_failed", error.Code);
        }
        finally
        {
            sql.CommandText = "DROP TRIGGER full";
            sql.ExecuteNonQuery();
        }
        var result = (await Export("markdown"))["content"]!;
        sql.CommandText = "SELECT count(*) FROM history";
        Assert.AreEqual(3L, sql.ExecuteScalar());
        string text = Encoding.UTF8.GetString(Convert.FromBase64String((string)result["bytes"]!));
        Assert.Contains("### Turn 1\n", text);
        Assert.Contains("### Turn 2 (incomplete)", text);
        Assert.Contains("Marseille", text);
        Assert.Contains("/ticket.png", text);
    }

    [TestMethod]
    public async Task AGapAndADamagedFrameDoNotHideLaterRowsOrDestroyTheDamagedBytes()
    {
        using var profile = new TemporaryProfile();
        File.WriteAllText(Path.Combine(profile.Root, "notes.jsonl"), """
            {"type":"warning","message":"before"}
            {"type":"warning","message":"removed"}
            {"type":"warning","message":"damaged"}
            {"type":"warning","message":"after"}
            """);
        await using (var host = new HostRuntime(profile.Root)) await ProfileStore.OpenAsync(host);
        string database = Path.Combine(profile.Root, "managed", "profile.sqlite3");
        using (var db = Database(database))
        using (var command = db.CreateCommand())
        {
            command.CommandText = "DELETE FROM history WHERE position=1; UPDATE history SET event=x'12AB34' WHERE position=2";
            command.ExecuteNonQuery();
        }
        await using (var host = await ApplicationHost.OpenAsync(profile.Root))
        {
            var log = host.Session("notes").Records;
            Assert.AreEqual("before", (string?)log[0]["event"]!["message"]);
            foreach (int row in new[] { 1, 2 }) Assert.AreEqual("unreadable_record", (string?)log[row]["event"]!["type"]);
            Assert.AreEqual("after", (string?)log[3]["event"]!["message"]);
            await host.OnHostAsync(() => log[0] = JsonNode.Parse("""{"event":{"type":"warning","message":"edited"}}""")!.AsObject());
        }
        using var check = Database(database);
        using var query = check.CreateCommand();
        query.CommandText = "SELECT hex(event) FROM history WHERE position=2";
        Assert.AreEqual("12AB34", query.ExecuteScalar());
    }

    [TestMethod]
    public async Task InterruptedUpgradeIsRetryableAndCannotPublishASecondWriter()
    {
        using var profile = new TemporaryProfile();
        var file = Path.Combine(profile.Root, "notes.jsonl");
        var text = """{"event":{"type":"item_completed","id":"a","content":{"kind":"user_message","text":"金曜日"}}}""";
        File.WriteAllText(file, text);
        using var stop = new CancellationTokenSource();
        await using (var host = new HostRuntime(profile.Root))
        {
            await Assert.ThrowsAsync<OperationCanceledException>(() => ProfileStore.OpenAsync(host, status =>
            {
                if ((string?)status["phase"] == "importing") stop.Cancel();
            }, stop.Token));
        }
        Assert.AreEqual(text, File.ReadAllText(file));
        await using var first = new HostRuntime(profile.Root);
        await ProfileStore.OpenAsync(first);
        await using var second = new HostRuntime(profile.Root);
        await Assert.ThrowsAsync<IOException>(() => ProfileStore.OpenAsync(second));
        Assert.AreEqual(1, first.Session("notes").Records.Count);
    }

    [TestMethod]
    public async Task AcknowledgedCommandIsNotDeliveredTwiceEvenAfterHostRestart()
    {
        using var profile = new TemporaryProfile();
        int sends = 0;
        async Task Send()
        {
            await using var host = new HostRuntime(profile.Root);
            await ProfileStore.OpenAsync(host);
            host.Command("send_turn", call =>
            {
                sends++;
                host.Sessions.TryAdd("thread", new("thread"));
                host.Append(host.Session("thread"), new(AgentKind.TurnStarted, new() { ["turn_id"] = "one" }));
                return Wire.Tag("session_id", "thread");
            });
            var ack = await host.InvokeAsync(new(Guid.NewGuid().ToString(), "laptop"), "command", "send_turn",
                new() { ["session_id"] = "thread", ["text"] = "一次" }, key: "replay");
            Assert.AreEqual("thread", (string?)ack["content"]);
            Assert.AreEqual(1, host.Session("thread").Records.Count);
        }
        await Send();
        await Send();
        Assert.AreEqual(1, sends);
    }

    [TestMethod]
    public async Task TheManagedPreviewKeepsItsHistoryAndHoldsUnsentMessages()
    {
        using var profile = new TemporaryProfile();
        var thread = Guid.NewGuid().ToString();
        var library = Path.Combine(profile.Root, "library.json");
        var data = $$"""
            {"Projects":["/project"],"Profiles":[],"Threads":[
              {"Id":"{{thread}}","Directory":"/project","Title":"Notes","Agent":{"Provider":"Codex"},
               "Updated":"2026-12-03T01:02:03Z","Archived":true,"Pinned":true,
               "Messages":[{"Id":"q","Text":"早上好","Role":"user"},{"Id":"a","Text":"こんにちは","Role":"assistant"}],
               "Queue":[{"Id":"queued","Text":"after reconnect","Role":"user"}]}
            ]}
            """;
        File.WriteAllText(library, data);
        await using var host = new HostRuntime(profile.Root);
        await ProfileStore.OpenAsync(host);
        var session = host.Session(thread);
        var history = SessionTimeline.Fold(session.Records);
        Assert.AreEqual("こんにちは", (string?)history.Last("a")!.Content["text"]);
        Assert.IsNotNull(session.Meta["archived_at"]);
        Assert.IsNotNull(session.Meta["pinned_at"]);
        Assert.IsTrue((bool)session.Extras["queue_held"]!);
        Assert.AreEqual("after reconnect", (string?)session.Extras["queue"]![0]!["text"]);
        Assert.AreEqual(data, File.ReadAllText(library));
    }
}
