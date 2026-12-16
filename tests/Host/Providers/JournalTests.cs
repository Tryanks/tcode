using System.Text;
using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class JournalTests
{
    private readonly string root = Directory.CreateDirectory(Path.Combine(AppContext.BaseDirectory,
        "provider-tests", Guid.NewGuid().ToString("N"))).FullName;
    private string Index => Path.Combine(root, "write-journals", "thread", "index.jsonl");

    [TestCleanup]
    public void Clean() => Directory.Delete(root, true);

    private Task<AgentEvent> Rewind(bool preview, string checkpoint)
        => AntigravityJournal.RewindAsync(root, "thread", new SessionCommand(preview ? SessionVerb.PreviewRewind : SessionVerb.Rewind,
            new JsonObject { ["mode"] = "files", ["checkpoint_id"] = checkpoint, ["checkpoints"] = new JsonArray(checkpoint) }), default);

    [TestMethod]
    public async Task EarliestRevisionWinsAcrossRestartsAndLaterConflictsAreShownBeforeRestoring()
    {
        var file = Path.Combine(root, "sample");
        var created = Path.Combine(root, "new");
        var other = Path.Combine(root, "untouched");
        await File.WriteAllTextAsync(other, "keep");
        var journal = new AntigravityJournal(root, "thread");
        async Task Save(string checkpoint, string? before, string after)
        {
            await File.WriteAllTextAsync(file, after);
            await journal.RecordAsync(checkpoint, file, before, after, true);
        }
        await Save("one", "\ufeff初始\r\n", "edit");
        await Save("one", "edit", "edit 2");
        journal = new(root, "thread");
        await Save("one", "edit 2", "edit 3");
        await Save("two", "edit 3", "last");
        await File.WriteAllTextAsync(created, "added");
        await journal.RecordAsync("two", created, null, "added", true);
        var lines = (await File.ReadAllLinesAsync(Index)).Select(line => JsonNode.Parse(line)!).ToArray();
        Assert.HasCount(5, lines);
        Assert.IsNull(lines[1]["before"]);
        Assert.IsNull(lines[2]["before"]);
        Assert.AreEqual("absent", lines[4].Text("before"));
        await File.WriteAllTextAsync(file, "external");
        var preview = await Rewind(true, "one");
        Assert.AreEqual(AgentKind.RewindPreviewed, preview.Kind);
        Assert.AreEqual("ready", preview.Fields.Object("result").Text("type"));
        var content = preview.Fields["result"]!.Object("content");
        Assert.AreEqual("modified_externally", content.Rows("conflicts").Single().Text("kind"));
        Assert.AreEqual(2, content.Object("files").Rows("files").Count());
        Assert.AreEqual("external", await File.ReadAllTextAsync(file));
        var result = await Rewind(false, "one");
        Assert.AreEqual(AgentKind.RewindCompleted, result.Kind);
        var restored = await File.ReadAllBytesAsync(file);
        Assert.IsTrue(Encoding.UTF8.GetBytes("\ufeff初始\r\n").SequenceEqual(restored));
        Assert.IsFalse(File.Exists(created));
        Assert.AreEqual("keep", await File.ReadAllTextAsync(other));
        Assert.IsEmpty(await File.ReadAllTextAsync(Index));
        Assert.IsEmpty((await Rewind(false, "one")).Fields.Object("files").Rows("files"));
    }

    [TestMethod]
    public async Task MismatchedDiffAndCorruptBlobsNeverReplaceDiskContents()
    {
        var file = Path.Combine(root, "work");
        var journal = new AntigravityJournal(root, "thread");
        await File.WriteAllTextAsync(file, "actual");
        await journal.RecordAsync("a", file, "before", "different", true);
        Assert.IsFalse(File.Exists(Index));
        await journal.RecordAsync("a", file, "before", "actual", true);
        var revision = JsonNode.Parse(await File.ReadAllTextAsync(Index)).Object("before").Text("blob")!;
        await File.WriteAllTextAsync(Path.Combine(root, "write-journals", "thread", "blobs", revision), "damaged");
        var failure = await Rewind(false, "a");
        Assert.AreEqual(AgentKind.RewindFailed, failure.Kind);
        Assert.AreEqual("actual", await File.ReadAllTextAsync(file));
        Assert.IsNotEmpty(await File.ReadAllTextAsync(Index));
    }
}
