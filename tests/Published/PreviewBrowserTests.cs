#if BROWSER_TESTS
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using Microsoft.Playwright;

namespace Tcode.Published.Tests;

[TestClass]
public sealed class PreviewBrowserTests
{
    [TestMethod]
    public async Task PreviewReadsAndOperatesARealDocumentAndInvalidatesStaleHandles()
    {
        using var playwright = await Playwright.CreateAsync();
        await using var browser = await playwright.Chromium.LaunchAsync(new()
        {
            ExecutablePath = Environment.GetEnvironmentVariable("TCODE_CHROMIUM"),
            Headless = true
        });
        var page = await browser.NewPageAsync();
        await page.AddInitScriptAsync(PreviewDocument.Initialize);
        await page.AddInitScriptAsync(PreviewDocument.ConsoleObserver);
        await page.RouteAsync("http://preview.test/**", r => r.FulfillAsync(new()
        {
            ContentType = "text/html",
            Body = """
                <meta charset="utf-8"><body><h1>Test account</h1>
                <form><label for="nick">Nickname</label><input id="nick" required>
                <input type="password" value="must not leak"><input type="checkbox" aria-label="Remember" checked>
                <button type="button">OK</button></form>
                <div id="panel" style="width:150px;height:120px;overflow:scroll"><div style="height:800px;width:800px">Rows</div></div>
                <iframe srcdoc="<button>Frame button</button>"></iframe>
                <section><template shadowrootmode="open"><textarea aria-label="Notes"></textarea></template></section>
                <script>
                console.warn('warning');
                console.error('sample message');
                nick.addEventListener('keydown',e=>{if(e.ctrlKey&&e.key==='Enter'){e.preventDefault();document.title=nick.value}});
                document.querySelector('button').onclick=()=>{location.hash='submitted'};
                </script>
                """
        }));
        await page.GotoAsync("http://preview.test/");
        var document = new PreviewDocument(async (body, _) =>
        {
            var data = await page.EvaluateAsync<JsonElement>("async()=>{"+body+"}");
            return JsonNode.Parse(data.GetRawText());
        });
        Task<JsonObject> Call(string method, JsonObject? input = null) => document.Invoke(method, input ?? new(), default);
        var snapshot = await Call("snapshot");
        var outline = (string)snapshot["outline"]!;
        string Ref(string needle)
        {
            var line = outline.Split('\n').Single(l => l.Contains(needle, StringComparison.Ordinal));
            return Regex.Match(line, @"@e\d+").Value;
        }
        Assert.Contains("heading \"Test account\" level=1", outline);
        Assert.Contains("checkbox \"Remember\" checked", outline);
        Assert.Contains("Frame button", outline);
        Assert.DoesNotContain("must not leak", outline);
        var nick = Ref("textbox \"Nickname\"");
        var note = Ref("Notes");
        Assert.IsNotEmpty(nick);
        Assert.IsNotEmpty(note);
        await Call("type", new() { ["ref"] = note, ["text"] = "message" });
        Assert.AreEqual("message", await page.Locator("textarea").InputValueAsync());
        await Call("type", new() { ["selector"] = "#nick", ["text"] = "小李" });
        await Call("press", new() { ["key"] = "👍" });
        await Call("press", new() { ["key"] = "Enter", ["modifiers"] = new JsonArray("Control") });
        var status = await Call("status");
        Assert.AreEqual("小李👍", (string?)status["title"]);
        Assert.AreEqual(1L, (long?)status["console"]?["warnings"]);
        Assert.AreEqual("sample message", (string?)status["console"]?["recentErrors"]?[0]?["text"]);
        var scroll = await Call("scroll", new() { ["selector"] = "#panel", ["delta_x"] = 45, ["delta_y"] = 78 });
        Assert.AreEqual(45, (int?)scroll["scrollLeft"]);
        Assert.AreEqual(78, (int?)scroll["scrollTop"]);
        Assert.AreEqual(0, await page.EvaluateAsync<int>("scrollY"));
        var rect = await Call("rect", new() { ["ref"] = Ref("Frame button") });
        Assert.IsTrue((double?)rect["width"] > 0 && (double?)rect["y"] > 120);
        await Call("click", new() { ["selector"] = "button" });
        var wait = document.WaitFor(new()
        {
            ["selector"] = "#complete", ["text"] = "Done", ["url_includes"] = "#submitted", ["timeout_ms"] = 4000L
        }, _ => true, () => null, default);
        await page.EvaluateAsync("document.body.insertAdjacentHTML('beforeend','<div id=complete>Done</div>')");
        Assert.IsTrue((bool)(await wait)["matched"]!);
        await Assert.ThrowsExactlyAsync<TimeoutException>(() => document.WaitFor(
            new() { ["url_includes"] = "unknown", ["timeout_ms"] = 50L }, _ => true, () => null, default));
        Assert.IsFalse(await document.TakeInput(default));
        await page.Locator("#nick").ClickAsync();
        Assert.IsTrue(await document.TakeInput(default));
        await Assert.ThrowsAsync<PlaywrightException>(() => Call("click", new() { ["ref"] = nick }));
        await Call("snapshot");
        await Call("click", new() { ["ref"] = nick });
        await page.ReloadAsync();
        await Call("snapshot");
        await Assert.ThrowsAsync<PlaywrightException>(() => Call("click", new() { ["ref"] = nick }));
    }
}
#endif
