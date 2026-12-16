using System.Text;
using System.Text.Json.Nodes;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class SessionSearchTests
{
    private static JsonObject Record(string id, string content, string type = "item_completed") =>
        new() { ["event"] = new JsonObject { ["id"] = id, ["type"] = type, ["content"] = JsonNode.Parse(content) } };

    private static async Task<JsonObject> Find(HostRuntime host, string query, int limit = 100, HostPeer? peer = null)
    {
        var reply = await host.InvokeAsync(peer ?? HostPeer.Local, "query", "search_session_content",
            new() { ["query"] = query, ["limit"] = limit });
        Assert.AreEqual("session_content_hits", (string?)reply["type"]);
        return reply["content"]!.AsObject();
    }

    private static string[] Ids(JsonObject reply) =>
        reply["hits"]!.AsArray().Select(hit => (string)hit!["entry_id"]!).ToArray();

    [TestMethod]
    public async Task TheHostSearchesFinalVisibleEntriesAndTracksLogReplacement()
    {
        using var profile = new TemporaryProfile();
        await using var host = new HostRuntime(profile.Root);
        host.Register(new HistoryModule());
        var thread = host.Sessions["one"] = new("one");
        thread.Records.AddRange([
            Record("user", """{"kind":"user_message","text":"Fix   the\nLOGIN flow","attachments":["diagram.png"]}"""),
            Record("command", """{"kind":"command_execution","command":"cat auth.cs","output":"excluded"}"""),
            Record("tool", """{"kind":"tool_call","name":"read_file","input":{"path":"验证/auth.cs"},"output":"excluded"}"""),
            Record("changes", """{"kind":"file_change","changes":[{"path":"src/auth.cs","diff":"excluded"}]}"""),
            Record("private", """{"kind":"reasoning","text":"excluded"}"""),
            Record("assistant", """{"kind":"assistant_message","text":"excluded draft"}""", "item_started"),
            Record("assistant", """{"kind":"assistant_message","text":"I updated Auth.cs"}"""),
            Record("plan", """{"kind":"plan","markdown":"Afterwards update auth.cs"}""")
        ]);
        await host.StartAsync();
        CollectionAssert.AreEqual(new[] { "command", "tool", "changes", "assistant", "plan" }, Ids(await Find(host, " AUTH.cs ")));
        CollectionAssert.AreEqual(new[] { "user" }, Ids(await Find(host, "diagram.png")));
        CollectionAssert.AreEqual(new[] { "tool" }, Ids(await Find(host, "验证/auth.cs")));
        Assert.AreEqual("Fix the LOGIN flow diagram.png", (string?)(await Find(host, "the login"))["hits"]![0]!["snippet"]);
        Assert.IsEmpty(Ids(await Find(host, "excluded")));
        Assert.IsEmpty(Ids(await Find(host, "  ")));
        Assert.IsEmpty(Ids(await Find(host, "auth.cs", 0)));
        var page = await Find(host, "auth.cs", 2);
        Assert.AreEqual(2, Ids(page).Length);
        Assert.AreEqual(true, (bool?)page["truncated"]);
        await host.OnHostAsync(() => thread.Records.Add(Record("follow", """{"kind":"assistant_message","text":"auth.cs verified"}""")));
        Assert.AreEqual(6, Ids(await Find(host, "auth.cs")).Length);
        await host.OnHostAsync(() => { thread.Records[^1] = Record("follow", """{"kind":"assistant_message","text":"replaced"}"""); });
        Assert.AreEqual(5, Ids(await Find(host, "auth.cs")).Length);
        await host.OnHostAsync(() => thread.Records.Clear());
        Assert.IsEmpty(Ids(await Find(host, "auth.cs")));
    }

    [TestMethod]
    public async Task SearchDoesNotSilentlyStopAfterTwentyPagesOrDiscloseAnUnrelatedProject()
    {
        using var profile = new TemporaryProfile();
        await using var host = new HostRuntime(profile.Root);
        host.Register(new HistoryModule());
        var thread = host.Sessions["allowed"] = new("allowed");
        thread.Meta["project_id"] = "work";
        var other = host.Sessions["elsewhere"] = new("elsewhere");
        other.Meta["project_id"] = "private";
        const string body = """{"kind":"assistant_message","text":"batch"}""";
        other.Records.Add(Record("other", body));
        for (int i = 0; i < 1012; i++) thread.Records.Add(Record("row" + i, body));
        await host.StartAsync();
        var space = new HostPeer("visitor", "browser", SpaceId: "public", ProjectIds: new HashSet<string> { "work" });
        var page = await Find(host, "batch", 1050, space);
        var ids = Ids(page);
        Assert.AreEqual(1012, ids.Length);
        Assert.AreEqual("row1011", ids[^1]);
        Assert.AreEqual(false, (bool?)page["truncated"]);
        await host.OnHostAsync(() => { thread.Meta["project_id"] = "private"; });
        Assert.IsEmpty(Ids(await Find(host, "batch", 1050, space)));
    }

    [TestMethod]
    public async Task MatchesAreCenteredOnWholeUnicodeCharacters()
    {
        using var profile = new TemporaryProfile();
        await using var host = new HostRuntime(profile.Root);
        host.Register(new HistoryModule());
        var thread = host.Sessions["one"] = new("one");
        thread.Records.Add(Record("phrase", """{"kind":"assistant_message","text":"  中文\nCAFÉ\t😀 "}"""));
        thread.Records.Add(Record("multi", """{"kind":"assistant_message","text":"İstanbul ÄBC"}"""));
        string emojis = string.Concat(Enumerable.Repeat("🌅", 140));
        thread.Records.Add(Record("long", $$"""{"kind":"assistant_message","text":"{{emojis}} needle {{emojis}}"}"""));
        await host.StartAsync();
        async Task<string?> Snippet(string query) => (string?)(await Find(host, query))["hits"]![0]!["snippet"];
        Assert.AreEqual("中文 CAFÉ 😀", await Snippet(" café "));
        Assert.AreEqual("İstanbul ÄBC", await Snippet("i\u0307stan"));
        Assert.AreEqual("İstanbul ÄBC", await Snippet("äbc"));
        string? match = await Snippet("NEEDLE");
        Assert.IsNotNull(match);
        Assert.AreEqual(142, match.EnumerateRunes().Count());
        StringAssert.StartsWith(match, "…");
        StringAssert.EndsWith(match, "…");
        StringAssert.Contains(match, " needle ");
        Assert.IsFalse(match.Contains('\ufffd'));
    }
}
