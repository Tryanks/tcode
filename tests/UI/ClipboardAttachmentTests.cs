using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Platform;
using Fuju.Testing;
using Meziantou.Framework.Imaging;
using Meziantou.Framework.Imaging.Formats;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class ClipboardAttachmentTests
{
    [TestMethod]
    public void TransferWorkerConfirmsInTheOwningWindowAndChecksTheRouteAgain()
    {
        using var fixture = new TimelineFixture(("send", [
            """{"type":"item_completed","id":"answer","content":{"kind":"assistant_message","text":"Attach your drawing"}}"""
        ]));
        var app = fixture.App;
        var shell = fixture.Shell;
        bool Confirm(string button, string route)
        {
            string path = "direct";
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(20));
            var answer = Task.Run(() => shell.ConfirmAttachment("plans.zip", "2 MiB", () => shell.Online &&
                AttachmentUpload.Decide(path, 2 << 20, 1 << 20) == AttachmentUpload.Decision.Confirm, timeout.Token));
            app.RunUntil(() => answer.IsCompleted || app.FindAllContainingText("Send anyway").Count != 0);
            Assert.IsFalse(answer.IsCompleted, answer.Exception?.Message);
            app.RunAnimations();
            Assert.IsNotEmpty(app.FindAllContainingText("plans.zip"));
            path = route;
            app.Click(app.FindByRole(SemanticRole.Button, button));
            app.RunAnimations();
            app.RunUntil(() => answer.IsCompleted);
            return answer.GetAwaiter().GetResult();
        }

        Assert.IsTrue(Confirm("Send anyway", "direct"));
        Assert.IsFalse(Confirm("Send anyway", "relay"));
        Assert.IsFalse(Confirm("Cancel", "direct"));
    }

    [TestMethod]
    public void UriListsOnlyAttachUniqueLocalPathsAndKeepFolderIdentity()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-paths-");
        try
        {
            var path = Path.Combine(directory.FullName, "a #1.txt");
            File.WriteAllText(path, "A");
            string file = new Uri(path).AbsoluteUri;
            var listing = string.Join("\r\n", "#comment", "copy", file, new Uri(directory.FullName).AbsoluteUri,
                "https://example.org/page", "file://server/share/name", file, "relative/path", path);
            var files = AttachmentClipboard.Paths(listing);
            Assert.AreEqual(2, files.Length);
            Assert.IsInstanceOfType<FileItem>(files[0]);
            Assert.AreEqual(path, files[0].LocalPath);
            Assert.IsInstanceOfType<FolderItem>(files[1]);
        }
        finally { directory.Delete(true); }
    }

    [TestMethod]
    public void WindowsBitmapHeadersAreRestoredBeforeImageConversion()
    {
        using var bitmap = new Image<Rgba32>(72, 48, new Rgba32(11, 12, 13));
        using var memory = new MemoryStream();
        bitmap.Save(memory, new BmpEncoder());
        var decoded = WindowsClipboard.BitmapFile(memory.ToArray().AsSpan(14));
        Assert.IsNotNull(decoded);
        var info = Meziantou.Framework.Imaging.Image.Identify(decoded);
        Assert.AreEqual(72, info.Width);
        Assert.AreEqual(48, info.Height);
        Assert.IsNull(WindowsClipboard.BitmapFile([40, 0, 0, 0]));
        Assert.IsNull(WindowsClipboard.BitmapFile(new byte[40]));
    }

    [TestMethod]
    public async Task ComposerLeavesOrdinaryTextPasteToTheEditorAndAttachesFilesOnlyOnPaste()
    {
        var profile = Directory.CreateTempSubdirectory("tcode-paste-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            string cwd = profile.CreateSubdirectory("notes").FullName;
            File.WriteAllText(Path.Combine(profile.FullName, "sessions.json"), new JsonObject
            {
                ["projects"] = new JsonArray(new JsonObject { ["id"] = "project", ["name"] = "Notes", ["root"] = cwd, ["created_at"] = 1 }),
                ["sessions"] = new JsonArray(new JsonObject { ["id"] = "notes", ["title"] = "Notes", ["provider"] = "codex",
                    ["cwd"] = cwd, ["project_id"] = "project", ["created_at"] = 1, ["updated_at"] = 1 })
            }.ToJsonString());
            var file = Path.Combine(profile.FullName, "paste-this.txt");
            File.WriteAllText(file, "content");
            using var app = UITest.Mount(() => new Workspace("", () => {}), new Fuju.Size(1200, 800));
            var ws = app.Find<Workspace>();
            try
            {
                ws.RequestThread("notes", null);
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "message-input") != null || ws.Error.Length != 0, TimeSpan.FromSeconds(30));
                Assert.IsEmpty(ws.Error, ws.Error);
                var editor = (TextEditorNode)app.FindByTestId("message-input");
                app.Click(editor);
                var modifier = OperatingSystem.IsMacOS() ? KeyModifiers.Meta : KeyModifiers.Control;
                app.Platform.TestClipboard.Text = "Review";
                app.Press('v', modifier);
                app.RunUntil(() => editor.Text == "Review");
                var clipboard = new ClipboardContent("ignored filename");
                clipboard.Set("text/uri-list", new Uri(file).AbsoluteUri);
                await app.Platform.TestClipboard.SetContentAsync(clipboard);
                Assert.IsFalse(app.FindAll<TextNode>().Any(n => n.Content == "paste-this.txt ×"));
                app.Press('v', modifier);
                app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content == "paste-this.txt ×"));
                Assert.AreEqual("Review", editor.Text);
                app.Click(app.FindByLabel("Remove file paste-this.txt"));
                app.RunUntil(() => !app.FindAll<TextNode>().Any(n => n.Content == "paste-this.txt ×"));
            }
            finally { app.Await(ws.ShutDownForQuit()); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            profile.Delete(true);
        }
    }
}
