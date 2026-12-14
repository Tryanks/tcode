using System.Text.Json.Nodes;

namespace Tcode.Tests;

[TestClass, DoNotParallelize, OSCondition(OperatingSystems.Linux)]
public sealed class AttachmentUploadTests
{
    [TestMethod]
    public async Task ManagedHostReceivesAllChunksAndCleansCancelledOrRemovedFiles()
    {
        var root = Directory.CreateTempSubdirectory("tcode-ui-upload-");
        string[] variables = ["HOME", "XDG_CONFIG_HOME", "TCODE_DATA_DIR"];
        var old = variables.ToDictionary(name => name, Environment.GetEnvironmentVariable);
        try
        {
            var documents = root.CreateSubdirectory("Documents");
            var config = root.CreateSubdirectory(".config");
            var profile = root.CreateSubdirectory("profile");
            var project = root.CreateSubdirectory("project");
            Environment.SetEnvironmentVariable("HOME", root.FullName);
            Environment.SetEnvironmentVariable("XDG_CONFIG_HOME", config.FullName);
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            File.WriteAllText(Path.Combine(config.FullName, "user-dirs.dirs"), "XDG_DOCUMENTS_DIR=\"$HOME/Documents\"\n");
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(30));
            var cancel = timeout.Token;
            await using var host = new Connection();
            await host.StartAsync(null, _ => { }, _ => { });
            var created = await host.RequestAsync("command", "create_project", new JsonObject { ["root"] = project.FullName }, cancel);
            var started = await host.RequestAsync("command", "start_draft", new JsonObject
            {
                ["project_id"] = created?["content"]?.DeepClone(), ["cwd"] = project.FullName
            }, cancel);
            string session = (string)started!["content"]!;
            var bytes = new byte[1024 * 1024 + 27];
            Random.Shared.NextBytes(bytes);
            var source = new MemoryAttachment("三次上传.bin", bytes);
            var locale = new Locale("en");
            Task<bool> Allow(long size) => Task.FromResult(size == bytes.Length);
            var progress = new List<int>();
            bool Any() => Directory.EnumerateFiles(documents.FullName, source.Name, SearchOption.AllDirectories).Any();

            var declined = await AttachmentUpload.Send(host, session, source, _ => Task.FromResult(false), progress.Add, locale, cancel);
            Assert.IsNull(declined);
            Assert.IsFalse(Any());
            using var interrupted = CancellationTokenSource.CreateLinkedTokenSource(cancel);
            await Assert.ThrowsAsync<OperationCanceledException>(() =>
                AttachmentUpload.Send(host, session, source, Allow, _ => interrupted.Cancel(), locale, interrupted.Token));
            Assert.IsFalse(Any());
            var retry = await AttachmentUpload.Send(host, session, source, Allow, progress.Add, locale, cancel);
            Assert.IsNotNull(retry);
            Assert.IsTrue(retry.Whole && retry.Uploaded);
            Assert.AreEqual(3, progress.Count);
            Assert.AreEqual(100, progress[^1]);
            Assert.IsTrue(Any());
            CollectionAssert.AreEqual(bytes, File.ReadAllBytes(retry.Path));
            await AttachmentUpload.Discard(host, session, retry.Path);
            Assert.IsFalse(Any());
        }
        finally
        {
            foreach (var (name, previous) in old) Environment.SetEnvironmentVariable(name, previous);
            root.Delete(recursive: true);
        }
    }
}
