using System.Text.Json.Nodes;
using Meziantou.Framework.Imaging;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class HostFilesTests
{
    private readonly DirectoryInfo home = Directory.CreateTempSubdirectory("tcode-files-");

    [TestCleanup]
    public void Cleanup() => home.Delete(true);

    [TestMethod]
    public async Task ProjectIconFollowsThePrimaryConfigurationAndExplicitOverride()
    {
        var root = home.CreateSubdirectory("project").FullName;
        var picture = Path.Combine(root, "legacy.png");
        using (var image = new Image<Rgba32>(200, 400, new Rgba32(32, 88, 200, 125))) image.Save(picture);
        await File.WriteAllTextAsync(Path.Combine(root, "t3.json"), """{"iconPath":"legacy.png"}""");
        var primary = Path.Combine(root, "tcode.json");
        await using var host = new HostRuntime(home.FullName).Register(new HostFiles(home.FullName));
        host.Projects["project"] = new JsonObject { ["id"] = "project", ["root"] = root };
        async Task<byte[]> Icon()
        {
            var response = await host.InvokeAsync(HostPeer.Local, "query", "read_project_icon",
                new JsonObject { ["project_id"] = "project", ["pixels"] = 80 });
            return Convert.FromBase64String(response.Required("content"));
        }

        var png = await Icon();
        HostFiles.ValidateIcon(png);
        using (var icon = Image.Load<Rgba32>(png))
        {
            Assert.AreEqual(40, icon.Width);
            Assert.AreEqual(80, icon.Height);
            Assert.IsFalse(icon.IsOpaque());
        }
        await File.WriteAllTextAsync(primary, "{}");
        await Assert.ThrowsAsync<ProtocolException>(Icon);
        await File.WriteAllTextAsync(primary, "{broken");
        await Assert.ThrowsAsync<ProtocolException>(Icon);
        host.Projects["project"]["icon_path"] = picture;
        CollectionAssert.AreEqual(png, await Icon());
        Assert.Throws<ProtocolException>(() => HostFiles.ValidateIcon(File.ReadAllBytes(picture)));
    }

    [TestMethod]
    public async Task PreviewKeepsSourceRatioTransparencyAndInvalidatesOnReplacement()
    {
        await using var host = new HostRuntime(home.FullName).Register(new HostFiles(home.FullName));
        var picture = Path.Combine(home.FullName, "photo.png");
        async Task<ImageInfo> Preview(bool cover)
        {
            var response = await host.InvokeAsync(HostPeer.Local, "query", "read_image_preview",
                new JsonObject { ["path"] = picture, ["pixels"] = 40, ["cover"] = cover });
            return Image.Identify(Convert.FromBase64String(response.Required("content")));
        }

        using (var image = new Image<Rgba32>(100, 200, new Rgba32(85, 80, 24))) image.Save(picture);
        var fit = await Preview(false);
        Assert.AreEqual(ImageFormat.Jpeg, fit.Format);
        Assert.AreEqual(20, fit.Width);
        Assert.AreEqual(80, (await Preview(true)).Height);
        using (var replacement = new Image<Rgba32>(300, 100, new Rgba32(32, 88, 200, 125))) replacement.Save(picture);
        var changed = await Preview(false);
        Assert.AreEqual(ImageFormat.Png, changed.Format);
        Assert.AreEqual(40, changed.Width);
    }

    [TestMethod]
    public async Task UploadsAreThreadOwnedOffsetCheckedAndRemovedWithTheirThread()
    {
        var scratch = Path.Combine(home.FullName, "Documents", "Tcode");
        var files = new HostFiles(scratch);
        await using var host = new HostRuntime(home.FullName).Register(files);
        host.Sessions["a"] = new SessionState("a");
        host.Sessions["b"] = new SessionState("b");
        async Task<string> Begin() => (await host.InvokeAsync(HostPeer.Local, "query", "begin_upload",
            new JsonObject { ["session_id"] = "a", ["name"] = "../../notes.txt", ["size"] = 6 })).Required("content");
        var path = await Begin();
        var other = await Begin();
        Assert.AreNotEqual(path, other);
        Assert.AreEqual("notes.txt", Path.GetFileName(path));
        Task<JsonObject> Write(string sessionId, int offset, string data) => host.InvokeAsync(HostPeer.Local, "query", "write_upload",
            new JsonObject { ["session_id"] = sessionId, ["path"] = path, ["offset"] = offset, ["bytes"] = data });
        await Write("a", 0, "YWJj");
        await Assert.ThrowsAsync<ProtocolException>(() => Write("b", 3, "ZGVm"));
        await Assert.ThrowsAsync<ProtocolException>(() => Write("a", 0, "ZGVm"));
        await Write("a", 3, "ZGVm");
        Assert.AreEqual("abcdef", await File.ReadAllTextAsync(path));
        await host.InvokeAsync(HostPeer.Local, "query", "discard_upload",
            new JsonObject { ["session_id"] = "a", ["path"] = other });
        Assert.IsFalse(Directory.Exists(Path.GetDirectoryName(other)));
        Assert.IsTrue(File.Exists(path));
        await files.CleanupAsync("a", CancellationToken.None);
        Assert.IsFalse(File.Exists(path));
        Assert.IsTrue(Directory.Exists(scratch));
    }

    [TestMethod]
    public async Task LegacyAbsoluteFoldersAreNormalizedOnlyForLocalOperations()
    {
        var root = home.CreateSubdirectory("checkout").FullName;
        var legacy = Path.Combine(root, "..", "checkout");
        await using var host = new HostRuntime(home.FullName);
        host.Projects["project"] = new JsonObject { ["id"] = "project", ["root"] = root };
        var local = new WorkspaceAccess(host, HostPeer.Local);
        Assert.AreEqual(WorkspaceAccess.RealPath(root), local.Workspace(legacy));
        Assert.AreEqual(WorkspaceAccess.RealPath(root), local.Read(legacy));
        Assert.Throws<ProtocolException>(() => local.Read("../checkout"));
        var peer = new HostPeer("remote", SpaceId: "space", ProjectIds: new HashSet<string> { "project" });
        var shared = new WorkspaceAccess(host, peer);
        Assert.Throws<ProtocolException>(() => shared.Read(legacy));
        Assert.Throws<ProtocolException>(() => shared.Workspace(legacy));
    }

    [TestMethod]
    public async Task SharedClientCanOnlyReadItsWorkspaceAndManageItsOwnAttachments()
    {
        var project = home.CreateSubdirectory("one").FullName;
        var source = Path.Combine(project, "file.txt");
        await File.WriteAllTextAsync(source, "hello");
        await using var host = new HostRuntime(home.FullName).Register(new HostFiles(home.FullName));
        host.Projects["one"] = new JsonObject { ["id"] = "one", ["root"] = project };
        host.Sessions["a"] = new SessionState("a") { Meta = new() { ["project_id"] = "one", ["cwd"] = project } };
        var peer = new HostPeer("remote", SpaceId: "space", ProjectIds: new HashSet<string> { "one" });
        Task<JsonObject> Read(string path, int limit) => host.InvokeAsync(peer, "query", "read_file_bytes",
            new JsonObject { ["path"] = path, ["max_bytes"] = limit });
        Assert.AreEqual("aGVsbG8=", (await Read(source, 5)).Required("content"));
        var failure = await Assert.ThrowsAsync<ProtocolException>(() => Read(source, 4));
        Assert.AreEqual("file_too_large", failure.Code);
        var other = Path.Combine(home.FullName, "outside.txt");
        await File.WriteAllTextAsync(other, "outside");
        await Assert.ThrowsAsync<ProtocolException>(() => Read(other, 100));
        if (!OperatingSystem.IsWindows())
        {
            var symlink = File.CreateSymbolicLink(Path.Combine(project, "link"), other);
            await Assert.ThrowsAsync<ProtocolException>(() => Read(symlink.FullName, 100));
        }
        var attachment = Path.Combine(home.FullName, "attachments", "a");
        var input = new JsonObject { ["dir"] = attachment, ["bytes"] = "YWJj", ["ext"] = "png" };
        var saved = await host.InvokeAsync(peer, "query", "save_attachment", input);
        var path = saved.Required("content");
        Assert.AreEqual("YWJj", (await Read(path, 3)).Required("content"));
        await Assert.ThrowsAsync<ProtocolException>(() => host.InvokeAsync(peer with { ViewOnly = true }, "query", "save_attachment", input));
        await Assert.ThrowsAsync<ProtocolException>(() => host.InvokeAsync(peer, "query", "remove_user_file", new() { ["path"] = source }));
        await host.InvokeAsync(peer, "query", "remove_user_file", new() { ["path"] = path });
        Assert.IsFalse(File.Exists(path));
        Assert.IsTrue(File.Exists(source));
    }
}
