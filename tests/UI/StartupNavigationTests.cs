using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class StartupNavigationTests
{
    [TestMethod]
    public void AWindowDiagnosticCannotFallBackToAllProcessesAfterAnInvalidSelection()
    {
        Assert.IsNull(new DesktopOptions(["--cu-smoke"]).SmokeProcessId);
        Assert.AreEqual(245, new DesktopOptions(["--cu-smoke", "--pid", "245"]).SmokeProcessId);
        Assert.Throws<ArgumentException>(() => new DesktopOptions(["--pid", "245"]));
        foreach (string id in new[] { "0", "-1", "window", "999999999999" })
            Assert.Throws<ArgumentException>(() => new DesktopOptions(["--cu-smoke", "--pid", id]));
    }

    [TestMethod]
    public void ExistingDesktopAndBrowserOnlyShortcutsStillSetTheHttpsPort()
    {
        var desktop = new DesktopOptions(["--web", "--listen", "::1", "--port", "48284"]);
        Assert.AreEqual("[::1]:48284", desktop.Hosting().Browser!.Listen.ToString());
        Assert.AreEqual(desktop.Hosting().Browser, new DesktopOptions(desktop.Forward.ToArray()).Hosting().Browser);
        Assert.IsNull(desktop.Hosting().Port);
        Assert.AreEqual("[::1]:48284", (string?)desktop.TakeBrowserRequest()?["listen"]);
        Assert.IsNull(desktop.TakeBrowserRequest());
        var only = new DesktopOptions(["--browser-only", "--port", "0"]);
        Assert.AreEqual("serve", only.Command);
        Assert.AreEqual(0, only.Hosting().Browser!.Listen.Port);
        Assert.AreEqual(false, only.Hosting().RemoteEnabled);
        var server = new DesktopOptions(["serve", "--port", "31419", "--browser-listen", "127.0.0.1:47555"]);
        Assert.AreEqual(47555, server.Hosting().Browser!.Listen.Port);
        Assert.AreEqual((ushort)31419, server.Hosting().Port);
        Assert.Throws<ArgumentException>(() => new DesktopOptions(["--listen", "::1"]));
        Assert.Throws<ArgumentException>(() => new DesktopOptions(["--web", "--listen", "invalid"]).Hosting());
        var browser = new DesktopOptions(["pair", "--browser", "--space", "team"]);
        Assert.AreEqual("pair", browser.Command);
        Assert.AreEqual("team", browser["--space"]);
        Assert.Throws<ArgumentException>(() => new DesktopOptions(["serve", "--browser"]));
        Assert.Throws<ArgumentException>(() => new DesktopOptions(["pair", "--space", "team"]));
    }

    [TestMethod]
    public void OnlyTheSupervisedServeRoleWatchesItsInputPipe()
    {
        Assert.IsFalse(new DesktopOptions(["serve"]).Has("--exit-on-stdin-close"));
        Assert.IsTrue(new DesktopOptions(["serve", "--exit-on-stdin-close"]).Has("--exit-on-stdin-close"));
        Assert.Throws<ArgumentException>(() => new DesktopOptions(["--exit-on-stdin-close"]));
        Assert.Throws<ArgumentException>(() => new DesktopOptions(["--stdio", "--exit-on-stdin-close"]));
    }

    [TestMethod]
    public void ALocalWindowDoesNotAnnounceReadOnlyAccessWhileWaitingForItsScope()
    {
        WithLibrary(profile =>
        {
            File.WriteAllText(Path.Combine(profile.FullName, "sessions.json"), """{"projects":[],"sessions":[]}""");
            return new DesktopOptions([]);
        }, (app, _) =>
        {
            app.RunUntil(() =>
            {
                Assert.IsEmpty(app.FindAllContainingText("View only"));
                Assert.IsEmpty(app.FindAllContainingText("only lets other devices view"));
                return app.TryFind(n => n.TestIdentifier == "draft-project-picker") != null;
            }, TimeSpan.FromSeconds(25));
        });
    }

    [TestMethod]
    [DataRow("alpha", false, "Alpha notes", null)]
    [DataRow("alpha", true, null, "First note")]
    [DataRow("new", true, "new", null)]
    [DataRow(null, true, null, "Recent note")]
    public void LaunchDirectoryScopesDraftAndLatestSelection(string? folder, bool latest, string? draft, string? title)
    {
        var args = new List<string>();
        WithLibrary(profile =>
        {
            if (folder != null) args.Add(profile.CreateSubdirectory(folder).FullName + Path.DirectorySeparatorChar);
            if (latest) args.Add("--open-latest");
            return new DesktopOptions(args.ToArray());
        }, (app, profile) =>
        {
            if (draft != null)
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "draft-project-picker") != null &&
                    app.Within("draft-project-picker").FindAll<TextNode>().Any(n => n.Content == draft), TimeSpan.FromSeconds(25));
            else WaitForTitle(app, title!);
            Assert.AreEqual(folder == "new" ? 3 : 2, ProfileReadback.ProjectCount(profile));
        });
    }

    [TestMethod]
    public async Task QuitWaitsForTheOfflineEditToReachDiskWithoutWaitingForAHost()
    {
        var profile = Directory.CreateTempSubdirectory("tcode-quit-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            var key = Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes("local")));
            var file = Path.Combine(profile.CreateSubdirectory("outbox").FullName, key + ".json");
            var delivery = new Connection.Delivery();
            Task<JsonNode?> reply;
            Task quit;
            using (File.Open(file + ".lock", FileMode.Create, FileAccess.ReadWrite, FileShare.None))
            {
                reply = delivery.Send("local", "rename_session", new JsonObject
                {
                    ["session_id"] = "a", ["title"] = "Last edit"
                }, CancellationToken.None);
                quit = delivery.FinishAsync();
                Assert.IsFalse(quit.IsCompleted);
            }
            await quit;
            var entries = JsonNode.Parse(File.ReadAllText(file))!.AsArray();
            Assert.AreEqual("Last edit", (string?)entries.Single()?["command"]?["content"]?["title"]);
            await Assert.ThrowsAsync<OperationCanceledException>(() => reply);
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            profile.Delete(recursive: true);
        }
    }

    [TestMethod]
    [DataRow(true, "Updated offline")]
    [DataRow(false, "Recent note")]
    public void PendingEditsReopenTheirThreadButReceiptsDoNot(bool pending, string expected)
    {
        WithLibrary(profile =>
        {
            const string edit = """
                {"key":"pending","command":{"type":"rename_session","content":{"session_id":"a","title":"Updated offline"}}},
                """;
            const string read = """
                {"key":"receipt","command":{"type":"mark_session_read","content":{"session_id":"c","through":20}}}
                """;
            var key = Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes("local")));
            File.WriteAllText(Path.Combine(profile.CreateSubdirectory("outbox").FullName, key + ".json"),
                "[" + (pending ? edit : "") + read + "]");
            return new DesktopOptions(["--open-latest"]);
        }, (app, _) => WaitForTitle(app, expected));
    }

    private static void WaitForTitle(UITest app, string expected) =>
        app.RunUntil(() => app.TryFind(n => n is TextNode t && t.TestIdentifier == "header-thread-title" &&
            t.Content == expected) != null, TimeSpan.FromSeconds(25));

    private static void WithLibrary(Func<DirectoryInfo, DesktopOptions> options, Action<UITest, DirectoryInfo> verify)
    {
        var profile = Directory.CreateTempSubdirectory("tcode-launch-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            var first = profile.CreateSubdirectory("alpha").FullName;
            var second = profile.CreateSubdirectory("beta").FullName;
            File.WriteAllText(Path.Combine(profile.FullName, "mobile.json"), """{"language":"en"}""");
            File.WriteAllText(Path.Combine(profile.FullName, "sessions.json"), JsonSerializer.Serialize(new
            {
                projects = new[] {
                    new { id = "alpha", name = "Alpha notes", root = first, created_at = 1 },
                    new { id = "beta", name = "Beta docs", root = second, created_at = 2 } },
                sessions = new[] {
                    new { id = "a", title = "First note", provider = "codex", project_id = "alpha", cwd = first, created_at = 20, updated_at = 30 },
                    new { id = "b", title = "Recent note", provider = "codex", project_id = "beta", cwd = second, created_at = 20, updated_at = 60 },
                    new { id = "c", title = "Older note", provider = "codex", project_id = "alpha", cwd = first, created_at = 10, updated_at = 20 } }
            }));
            var workspace = new Workspace("", () => {}) { LaunchOptions = options(profile) };
            using var app = UITest.Mount(() => workspace, new Size(1200, 800));
            try
            {
                verify(app, profile);
                Assert.IsEmpty(workspace.Error, workspace.Error);
            }
            finally { app.Await(workspace.ShutDownForQuit(), TimeSpan.FromSeconds(30)); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            profile.Delete(recursive: true);
        }
    }
}
