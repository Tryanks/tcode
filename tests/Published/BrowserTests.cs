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
        await using var browser = await playwright.Chromium.LaunchAsync(new()
        {
            Args = ["--ignore-certificate-errors-spki-list=" + app.PublicKey, "--enable-unsafe-swiftshader"],
            ExecutablePath = Environment.GetEnvironmentVariable("TCODE_CHROMIUM"),
            Headless = true
        });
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
        var state = await signedIn.JsonAsync();
        Assert.AreEqual(guest, state!.Value.GetProperty("view_only").GetBoolean());
        Assert.IsTrue(await sessions.WaitAsync(TimeSpan.FromSeconds(30), app.Token), string.Join("\n", errors));
        var cookie = (await context.CookiesAsync()).Single();
        Assert.IsTrue(cookie.HttpOnly && cookie.Secure && cookie.SameSite == SameSiteAttribute.Strict);
        if (!guest) await RefreshReview(page);
        await page.SetViewportSizeAsync(390, 844);
        await page.ReloadAsync(new() { WaitUntil = WaitUntilState.NetworkIdle });
        Assert.IsTrue(await sessions.WaitAsync(TimeSpan.FromSeconds(30), app.Token), string.Join("\n", errors));
        Assert.AreEqual(app.Origin.ToString(), page.Url);
        Assert.IsEmpty(errors);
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

    private static async Task RefreshReview(IPage page)
    {
        ILocator Button(string label) => page.GetByRole(AriaRole.Button, new() { Name = label, Exact = true });
        async Task Click(ILocator control) => await control.ClickAsync(new() { Force = true, Timeout = 12000 });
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
                await refresh.HoverAsync(new() { Force = true, Timeout = 12000 });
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
