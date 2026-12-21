using System.Runtime.InteropServices;
using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Computer;
using static Tcode.Host.ToolValues;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ComputerTests
{
    private static WindowRoot Editor => new(int.MaxValue, 6, "window", "Editor", "editor", "Draft", new(0, 0, 600, 350), "@r1");

    private static AccessibilityTree Form(AccessibilityTree? old = null)
    {
        var node = new UiNode("AXWindow", Editor.Frame) { Title = Editor.Title };
        if (old != null) node.Children.Add(new("AXStaticText", new(10, 70, 100, 30)) { Value = "Published" });
        node.Children.Add(new("AXButton", new(10, 10, 100, 30)) { Title = "Publish", Actions = ["AXPress"] });
        node.Children.Add(new("AXTextField", new(120, 10, 100, 30)) { Title = "Secret", Protected = true });
        node.Children.Add(new("AXTextArea", new(10, 90, 300, 100)) { Title = "Post", Value = new('界', 20_000) });
        return new(node, old);
    }

    [TestMethod]
    public void CachedReferencesSurviveReorderingAndStateEvictionLeavesRecentStatesIntact()
    {
        var cache = new ObservationCache();
        var start = cache.Save(Editor, Form());
        var successor = cache.Save(Editor, Form(start.Tree), ["press @e2"]);
        Assert.AreEqual("Publish", successor.Tree.Element("@e2").Title);
        Assert.AreEqual(1, successor.Tree.Element("@e2").Path.Single());
        Assert.IsTrue(successor.Tree.Matches(new() { ["scope_ref"] = "@e1", ["text"] = "published" }));
        Assert.IsFalse(start.Tree.Matches(new() { ["text"] = "published" }));
        Assert.Contains("Published", successor.Tree.Diff(start.Tree).Text);
        Assert.Contains("press @e2", successor.Summary);
        Assert.Contains("Publish", start.Search("Publsih", "button"));
        Assert.Contains("matches: 0", start.Search("Publsih", "link"));
        Assert.IsTrue(Editor.Matches(new() { ["app"] = "edit", ["text"] = "draft" }));
        for (int i = 0; i < 6; i++) cache.Save(Editor, Form());
        Assert.AreSame(start, cache.Get(start.Id));
        cache.Save(Editor, Form());
        Assert.AreEqual("state_evicted", Assert.ThrowsExactly<ProtocolException>(() => cache.Get(successor.Id)).Code);
        Assert.AreSame(start, cache.Get(start.Id));
    }

    [TestMethod]
    public void TextPagesRespectOwnershipAndByteBoundaries()
    {
        var cache = new ObservationCache();
        var state = cache.Save(Editor, Form());
        var args = new JsonObject { ["ref"] = "@e4", ["state_id"] = state.Id };
        var first = cache.Page(args);
        Assert.Contains("next_offset: 16383", first);
        Assert.DoesNotContain("�", first);
        args["offset"] = 1;
        Assert.AreEqual("invalid_offset", Assert.ThrowsExactly<ProtocolException>(() => cache.Page(args)).Code);
        string preview = cache.Bound(state.Id, state.Tree.Element("@e4").Content);
        Assert.Contains("truncated", preview);
        var continuation = preview.Split("with ref ", StringSplitOptions.None)[1].Split(' ')[0];
        args = new() { ["ref"] = continuation, ["state_id"] = "other" };
        Assert.AreEqual("wrong_state", Assert.ThrowsExactly<ProtocolException>(() => cache.Page(args)).Code);
        args.Remove("state_id");
        Assert.Contains("offset: 16383", cache.Page(args));
    }

    [TestMethod]
    public void InputRejectsProtectedChangedAndOutOfWindowTargetsBeforeDelivery()
    {
        var state = new ObservationCache().Save(Editor, Form());
        var request = DesktopInput.Parse(state, new() { ["action"] = "press", ["ref"] = "@e2" });
        Assert.AreEqual(new ScreenPoint(60, 25), request.Point);
        request.RequireCurrent(state.Tree.Element("@e2"));
        Assert.ThrowsExactly<ProtocolException>(() => request.RequireCurrent(new("button", new(10, 10, 100, 30)) { Title = "Other" }));
        Assert.ThrowsExactly<ProtocolException>(() => DesktopInput.Parse(state, new() { ["action"] = "press", ["ref"] = "@e3" }));
        Assert.ThrowsExactly<ProtocolException>(() => DesktopInput.Parse(state, new()
        {
            ["action"] = "drag", ["path"] = new JsonArray(new JsonArray(40, 50), new JsonArray(601, 350))
        }));
        Assert.ThrowsExactly<ProtocolException>(() => request.Validate(Editor with { Pid = Environment.ProcessId }));
        var chord = KeyChord.Parse(new JsonArray("Control+Shift", "P"));
        Assert.IsTrue(chord.Control && chord.Shift && chord.Key == "p");
        Assert.ThrowsExactly<ProtocolException>(() => KeyChord.Parse(new JsonArray("a", "b")));
        var set = DesktopInput.Parse(state, new() { ["action"] = "set_text", ["ref"] = "@e4", ["text"] = "new content" });
        Assert.DoesNotContain("new content", set.Summary);
    }

    [TestMethod]
    public void WindowPixelsProduceAValidLosslessImage()
    {
        nint source = Marshal.AllocHGlobal(4);
        try
        {
            Marshal.WriteInt32(source, 0x4080ff);
            byte[] png = DesktopPixels.Encode(source, 1, 1);
            CollectionAssert.AreEqual(new byte[] { 137, 80, 78, 71, 13, 10, 26, 10 }, png[..8]);
            Assert.AreEqual(1, png[19]);
            Assert.AreEqual(1, png[23]);
            Assert.ThrowsExactly<ProtocolException>(() => DesktopPixels.Encode(source, 100000, 100000));
        }
        finally { Marshal.FreeHGlobal(source); }
    }

    [TestMethod]
    public async Task HostOffersAllFiveServersWithPlatformAndInputPermissionChecks()
    {
        await using var profile = new ToolProfile();
        var host = profile.Host;
        var session = profile.Add(provider: "claude_code");
        await host.StartAsync();
        var endpoints = await host.OnHostAsync(() =>
        {
            host.Settings["computer_use"] = new JsonObject { ["enabled"] = true, ["allow_input"] = false };
            host.NotifySettingsChanged();
            return host.Tools!.AttachAsync(session, default);
        });
        Assert.AreEqual(5, endpoints.Count);
        var status = await host.InvokeAsync(profile.First, "query", "computer_use_permissions", new(), default);
        Assert.AreEqual("computer_use_permissions", Text(status["type"]));
        using var client = new ToolClient(endpoints.Single(server => server.Name == McpServer.ComputerUse));
        Assert.AreEqual(8, Objects((await client.Rpc("tools/list"))["tools"]).Count());
        if (Text(status["content"]?["platform"]) == "unsupported")
        {
            Assert.Contains("unsupported", await ToolsModule.ComputerUseSmokeAsync());
            var error = await client.Call("find_roots");
            Assert.IsTrue(Flag(error["isError"]));
            Assert.Contains("unsupported", Objects(error["content"]).Single().Required("text"));
        }
        var input = await client.Call("act_ui", new() { ["state_id"] = "missing", ["actions"] = new JsonArray() });
        Assert.IsTrue(Flag(input["isError"]));
        Assert.DoesNotContain("no longer cached", Objects(input["content"]).Single().Required("text"));
        await host.OnHostAsync(() => host.Tools!.DetachAsync(session.Id));
        using var response = await client.Post("ping");
        Assert.AreEqual(System.Net.HttpStatusCode.Unauthorized, response.StatusCode);
    }
}
