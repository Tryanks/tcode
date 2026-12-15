#if BROWSER_TESTS
using System.Collections.Concurrent;
using System.Text.Json;
using Microsoft.Playwright;

namespace Tcode.Published.Tests;

[TestClass]
public sealed class BrowserTests
{
    [TestMethod]
    [DataRow(false)]
    [DataRow(true)]
    public async Task ChromiumSignsInAndReceivesTheSessionIndexAtBothSizes(bool guest)
    {
        await using var app = new Package();
        if (!guest) SeedReview(app.Profile("server"));
        var password = Guid.NewGuid().ToString("N");
        var initialized = await app.Run("server", password, "set-password", "--password-stdin");
        Assert.AreEqual(0, initialized.Code, initialized.Error);
        await app.Start(native: false);
        string credential = guest ? await app.Command("server", "pair", "--browser") : password;
        using var playwright = await Playwright.CreateAsync();
        await using var browser = await OpenChromium(playwright, app);
        await using var context = await browser.NewContextAsync(new()
        {
            ViewportSize = new() { Width = 1200, Height = 800 }, Locale = "en-US"
        });
        var page = await context.NewPageAsync();
        var errors = new ConcurrentQueue<string>();
        page.PageError += (_, error) => errors.Enqueue(error);
        page.Console += (_, message) =>
        {
            if (message.Type == "error" && message.Text.Contains("Exception", StringComparison.Ordinal))
                errors.Enqueue(message.Text);
        };
        var sessions = new SemaphoreSlim(0);
        page.WebSocket += (_, socket) =>
        {
            if (socket.Url != new UriBuilder(app.Origin) { Scheme = "wss", Path = "/ws" }.Uri.ToString())
                errors.Enqueue("Unexpected WebSocket endpoint");
            socket.FrameReceived += (_, frame) =>
            {
                if (frame.Text?.Contains("\"index_snapshot\"", StringComparison.Ordinal) == true) sessions.Release();
            };
        };
        await SignIn(app, page, credential, guest);
        Assert.IsTrue(await sessions.WaitAsync(TimeSpan.FromSeconds(30), app.Token), string.Join("\n", errors));
        var cookie = (await context.CookiesAsync()).Single();
        Assert.IsTrue(cookie.HttpOnly && cookie.Secure && cookie.SameSite == SameSiteAttribute.Strict);
        if (!guest)
        {
            await DownloadReview(page);
            await RefreshReview(page);
        }
        await page.SetViewportSizeAsync(390, 844);
        await page.ReloadAsync(new() { WaitUntil = WaitUntilState.NetworkIdle });
        Assert.IsTrue(await sessions.WaitAsync(TimeSpan.FromSeconds(30), app.Token), string.Join("\n", errors));
        Assert.AreEqual(app.Origin.ToString(), page.Url);
        Assert.IsEmpty(errors);
    }

    [TestMethod]
    public async Task LoopbackAttachmentAboveTwoMiBReachesTheSelectedThreadAndCanBeRemoved()
    {
        await using var app = new Package();
        app.BrowserHome = Directory.CreateDirectory(app.Profile("browser-home")).FullName;
        var config = Directory.CreateDirectory(Path.Join(app.BrowserHome, ".config")).FullName;
        Directory.CreateDirectory(Path.Join(app.BrowserHome, "Documents"));
        File.WriteAllText(Path.Join(config, "user-dirs.dirs"), "XDG_DOCUMENTS_DIR=\"$HOME/Documents\"\n");
        SeedReview(app.Profile("server"));
        string password = Guid.NewGuid().ToString("N");
        var initialized = await app.Run("server", password, "set-password", "--password-stdin");
        Assert.AreEqual(0, initialized.Code, initialized.Error);
        await app.Start(native: false);
        using var playwright = await Playwright.CreateAsync();
        await using var browser = await OpenChromium(playwright, app);
        var page = await browser.NewPageAsync(new() { ViewportSize = new() { Width = 1200, Height = 800 }, Locale = "en-US" });
        ILocator Button(string label) => page.GetByRole(AriaRole.Button, new() { Name = label, Exact = true });
        const string name = "行程 notes.bin";
        var bytes = new byte[(2 << 20) + 17];
        Random.Shared.NextBytes(bytes);
        var uploaded = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
        var errors = new ConcurrentQueue<string>();
        page.PageError += (_, error) => errors.Enqueue(error);
        page.WebSocket += (_, socket) => socket.FrameReceived += (_, frame) =>
        {
            if (frame.Text is not { } text || !text.Contains("\"upload_begun\"", StringComparison.Ordinal)) return;
            using var packet = JsonDocument.Parse(text);
            var result = packet.RootElement.GetProperty("content").GetProperty("result").GetProperty("Ok");
            uploaded.TrySetResult(result.GetProperty("content").GetString()!);
        };
        try
        {
            await SignIn(app, page, password, false);
            await Click(Button("Thread Notebook search"));
            var target = await SurfacePoint(Button("Add"));
            string file = Path.Join(app.BrowserHome, name);
            await File.WriteAllBytesAsync(file, bytes, app.Token);
            var driver = await page.Context.NewCDPSessionAsync(page);
            foreach (string type in new[] { "dragEnter", "dragOver", "drop" })
                await driver.SendAsync("Input.dispatchDragEvent", new Dictionary<string, object>
                {
                    ["type"] = type, ["x"] = target.X, ["y"] = target.Y,
                    ["data"] = new { items = Array.Empty<object>(), files = new[] { file }, dragOperationsMask = 1 }
                });
            await driver.DetachAsync();
            var path = await uploaded.Task.WaitAsync(TimeSpan.FromSeconds(12), app.Token);
            Assert.AreEqual(name, Path.GetFileName(path));
            Assert.AreEqual("review", Directory.GetParent(path)?.Parent?.Name);
            var remove = Button("Remove file " + name);
            await remove.WaitForAsync();
            while (new FileInfo(path).Length != bytes.Length) await Task.Delay(20, app.Token);
            CollectionAssert.AreEqual(bytes, await File.ReadAllBytesAsync(path, app.Token));
            await Click(remove);
            while (File.Exists(path)) await Task.Delay(20, app.Token);
            Assert.IsEmpty(errors);
        }
        catch
        {
            Console.Error.WriteLine(string.Join("\n", errors) + "\n" + await page.Locator("body").AriaSnapshotAsync());
            throw;
        }
    }

    private static Task<IBrowser> OpenChromium(IPlaywright playwright, Package app) =>
        playwright.Chromium.LaunchAsync(new()
        {
            Args = ["--ignore-certificate-errors-spki-list=" + app.PublicKey, "--enable-unsafe-swiftshader"],
            ExecutablePath = Environment.GetEnvironmentVariable("TCODE_CHROMIUM"),
            Headless = true
        });

    private static async Task SignIn(Package app, IPage page, string credential, bool guest)
    {
        var role = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        page.WebSocket += (_, socket) => socket.FrameReceived += (_, frame) =>
        {
            if (role.Task.IsCompleted || frame.Text is not { } text || !text.Contains("\"scope_snapshot\"", StringComparison.Ordinal)) return;
            using var packet = JsonDocument.Parse(text);
            var scope = packet.RootElement.GetProperty("content").GetProperty("event").GetProperty("content");
            role.TrySetResult(scope.TryGetProperty("view_only", out var viewer) && viewer.GetBoolean());
        };
        var ready = page.WaitForResponseAsync(app.Origin + "auth/state");
        await page.GotoAsync(app.Origin.ToString(), new() { WaitUntil = WaitUntilState.NetworkIdle });
        Assert.IsTrue((await ready).Ok);
        var field = page.GetByLabel("Password", new() { Exact = true });
        await field.WaitForAsync();
        var login = page.WaitForResponseAsync(app.Origin + "auth/login");
        await field.ClickAsync();
        await page.Keyboard.TypeAsync(credential);
        await page.Keyboard.PressAsync("Enter");
        var signedIn = await login;
        Assert.IsTrue(signedIn.Ok);
        Assert.AreEqual(guest, await role.Task.WaitAsync(TimeSpan.FromSeconds(30), app.Token));
    }

    [TestMethod]
    [DataRow(false)]
    [DataRow(true)]
    public async Task TwoTabsKeepSeparateOfflineEditsAcrossHostRestart(bool closeTabs)
    {
        await using var app = new Package();
        string folder = Directory.CreateDirectory(Path.Combine(app.Profile("server"), "notes")).FullName;
        File.WriteAllText(Path.Combine(app.Profile("server"), "sessions.json"), JsonSerializer.Serialize(new
        {
            projects = new[] { new { id = "notes", name = "Notes", root = folder, created_at = 100 } },
            sessions = new[] { "Alpha", "Bravo" }.Select(title => new
            {
                id = title, title, provider = "codex", cwd = folder, project_id = "notes", created_at = 101, updated_at = 102
            })
        }));
        string password = Guid.NewGuid().ToString("N");
        var setup = await app.Run("server", password, "set-password", "--password-stdin");
        Assert.AreEqual(0, setup.Code, setup.Error);
        await app.Start(native: false);
        using var playwright = await Playwright.CreateAsync();
        await using var browser = await OpenChromium(playwright, app);
        await using var context = await browser.NewContextAsync(new()
        {
            ViewportSize = new() { Width = 1200, Height = 844 }, Locale = "en-US"
        });
        var edits = new ConcurrentDictionary<string, string>();
        async Task<IPage> OpenTab(bool login = false)
        {
            var page = await context.NewPageAsync();
            page.WebSocket += (_, socket) => socket.FrameSent += (_, frame) =>
            {
                if (frame.Text is not { } line || !line.Contains("\"rename_session\"", StringComparison.Ordinal)) return;
                using var packet = JsonDocument.Parse(line);
                var message = packet.RootElement;
                var command = message.GetProperty("payload").GetProperty("content");
                string key = message.GetProperty("key").GetString()!;
                edits[key] = command.GetProperty("content").GetProperty("title").GetString()!;
            };
            if (login) await SignIn(app, page, password, guest: false);
            else await page.GotoAsync(app.Origin.ToString(), new() { WaitUntil = WaitUntilState.NetworkIdle });
            return page;
        }

        var one = await OpenTab(login: true);
        await Thread(one, "Alpha").WaitForAsync();
        var two = await OpenTab();
        await Thread(two, "Bravo").WaitForAsync();
        await app.Stop();
        await RenameOffline(one, "Alpha");
        await RenameOffline(two, "Bravo");
        if (closeTabs)
        {
            await one.CloseAsync();
            await two.CloseAsync();
        }
        await app.Start(native: false);
        if (closeTabs)
        {
            one = await OpenTab();
            two = await OpenTab();
        }
        foreach (var page in new[] { one, two })
        {
            await page.BringToFrontAsync();
            await Thread(page, "Offline Alpha").WaitForAsync();
            await Thread(page, "Offline Bravo").WaitForAsync();
        }
        await one.ReloadAsync(new() { WaitUntil = WaitUntilState.NetworkIdle });
        await Thread(one, "Offline Alpha").WaitForAsync();
        await Thread(one, "Offline Bravo").WaitForAsync();
        CollectionAssert.AreEquivalent(new[] { "Offline Alpha", "Offline Bravo" }, edits.Values.ToArray());
    }

    private static ILocator Thread(IPage page, string title) =>
        page.GetByRole(AriaRole.Button, new() { Name = "Thread " + title, Exact = true });

    private static async Task<(float X, float Y)> SurfacePoint(ILocator control)
    {
        var visible = control.Filter(new() { Visible = true });
        var clock = System.Diagnostics.Stopwatch.StartNew();
        (float X, float Y, float Width, float Height)? previous = null;
        while (clock.ElapsedMilliseconds < 12000)
        {
            var box = await visible.BoundingBoxAsync(new() { Timeout = Math.Max(1, 12000 - clock.ElapsedMilliseconds) });
            if (box is { Width: > 0, Height: > 0 } && previous == (box.X, box.Y, box.Width, box.Height))
                return (box.X + box.Width / 2, box.Y + box.Height / 2);
            previous = box == null ? null : (box.X, box.Y, box.Width, box.Height);
            await Task.Delay(16);
        }
        throw new TimeoutException($"No stable position for {control} on the Fuju surface.");
    }

    private static async Task Click(ILocator control, MouseButton button = MouseButton.Left)
    {
        var point = await SurfacePoint(control);
        await control.Page.Mouse.ClickAsync(point.X, point.Y, new() { Button = button });
    }

    private static async Task RenameOffline(IPage page, string name)
    {
        await page.BringToFrontAsync();
        await page.GetByText("Reconnecting", new() { Exact = true }).First.WaitForAsync(new() { State = WaitForSelectorState.Attached });
        await Click(Thread(page, name), MouseButton.Right);
        await Click(page.GetByRole(AriaRole.Menuitem, new() { Name = "Rename thread", Exact = true }));
        var input = page.GetByTestId("thread-rename-input");
        await input.WaitForAsync();
        await page.Keyboard.PressAsync("Control+a");
        await page.Keyboard.TypeAsync("Offline " + name);
        await page.Keyboard.PressAsync("Enter");
        await input.WaitForAsync(new() { State = WaitForSelectorState.Detached });
    }

    private static void SeedReview(string profile)
    {
        var root = Directory.CreateDirectory(Path.Combine(profile, "notebook")).FullName;
        var link = new
        {
            source = "manual", linked_at = 100, url = "https://code.example.invalid/fixture/notes/pull/1",
            key = new { host = "code.example.invalid", repository = "fixture/notes", number = 1 },
            snapshot = new { title = "Normalize search", state = "open", head_branch = "search", base_branch = "main",
                synced_at = 100, is_draft = false, author = new { login = "editor" } }
        };
        File.WriteAllText(Path.Combine(profile, "sessions.json"), JsonSerializer.Serialize(new
        {
            projects = new[] { new { id = "notes", name = "Notebook", root, created_at = 100 } },
            sessions = new[] { new { id = "review", title = "Notebook search", provider = "codex", cwd = root,
                project_id = "notes", created_at = 101, updated_at = 102, pull_requests = new[] { link } } }
        }));
    }

    private static async Task DownloadReview(IPage page)
    {
        await Click(Thread(page, "Notebook search"), MouseButton.Right);
        await Click(page.GetByRole(AriaRole.Menuitem, new() { Name = "Export as Markdown", Exact = true }));
        var dialog = page.GetByRole(AriaRole.Dialog, new() { Name = "Export thread", Exact = true });
        var notice = page.GetByRole(AriaRole.Alert).Filter(new() { HasText = "Notebook search.md" });
        var download = await page.RunAndWaitForDownloadAsync(() =>
            Task.WhenAll(notice.WaitForAsync(),
                Click(dialog.GetByRole(AriaRole.Button, new() { Name = "Download", Exact = true }))));
        Assert.AreEqual("Notebook search.md", download.SuggestedFilename);
        using var reader = new StreamReader(await download.CreateReadStreamAsync());
        StringAssert.Contains(await reader.ReadToEndAsync(), "# Notebook search");
        await notice.WaitForAsync(new() { State = WaitForSelectorState.Detached, Timeout = 12000 });
    }

    private static async Task RefreshReview(IPage page)
    {
        ILocator Button(string label) => page.GetByRole(AriaRole.Button, new() { Name = label, Exact = true });
        await Click(Button("Thread Notebook search"));
        await Click(Button("Toggle diff panel"));
        await Click(page.GetByRole(AriaRole.Tab, new() { Name = "Pull requests" }));
        for (int round = 0; round < 12; round++)
        {
            try
            {
                await Click(Button("Normalize search"));
                await Button("Retry").WaitForAsync(new() { Timeout = 12000 });
                var refresh = Button("Refresh");
                var point = await SurfacePoint(refresh);
                await page.Mouse.MoveAsync(point.X, point.Y);
                await page.GetByRole(AriaRole.Tooltip, new() { Name = "Refresh" }).WaitForAsync(new() { Timeout = 8000 });
                await using var previous = await refresh.ElementHandleAsync();
                await Click(refresh);
                await previous.WaitForElementStateAsync(ElementState.Hidden, new() { Timeout = 12000 });
                await Button("Retry").WaitForAsync(new() { Timeout = 12000 });
                await Click(Button("Back to pull requests"));
                await Button("Normalize search").WaitForAsync(new() { Timeout = 12000 });
            }
            catch
            {
                Console.Error.WriteLine($"Round {round + 1} {await page.Locator("body").AriaSnapshotAsync()}");
                throw;
            }
        }
        await Click(Button("Settings"));
        await Click(Button("Remote"));
        await page.GetByTestId("settings-content").Filter(new() { HasText = "This host is running in browser-only mode" })
            .WaitForAsync(new() { Timeout = 12000 });
    }
}
#endif
