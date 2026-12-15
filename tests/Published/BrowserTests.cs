#if BROWSER_TESTS
using System.Collections.Concurrent;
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
        await page.SetViewportSizeAsync(390, 844);
        await page.ReloadAsync(new() { WaitUntil = WaitUntilState.NetworkIdle });
        Assert.IsTrue(await sessions.WaitAsync(TimeSpan.FromSeconds(30), app.Token), string.Join("\n", errors));
        Assert.AreEqual(app.Origin.ToString(), page.Url);
        Assert.IsEmpty(errors);
    }
}
#endif
