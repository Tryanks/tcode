namespace Tcode.Tests;

[TestClass]
public sealed class MarkdownTargetTests
{
    [TestMethod]
    public void LinkTargetsUseTheThreadMachineAndPreserveTheEventOffset()
    {
        Assert.AreEqual(new ThreadAnchor("abc", null, null), ThreadAnchor.Parse("tcode-thread://abc"));
        Assert.AreEqual(new ThreadAnchor("abc", null, 0), ThreadAnchor.Parse("tcode-thread://abc#0"));
        Assert.AreEqual(new ThreadAnchor("abc", "office", 42), ThreadAnchor.Parse("tcode-thread://abc@office#42"));
        Assert.AreEqual(new ThreadAnchor("abc", null, null), ThreadAnchor.Parse("tcode-thread://abc#-1"));
        Assert.IsNull(ThreadAnchor.Parse("tcode-thread://@office#4"));
        Assert.IsNull(ThreadAnchor.Parse("https://example.com/thread"));
    }

    [TestMethod]
    [DataRow("https://example.org/test#L12")]
    [DataRow("mailTo:hello@example.org")]
    [DataRow("data:image/svg+xml;base64,")]
    [DataRow("javascript:alert(1)")]
    [DataRow("foo%3A%2F%2Fbar")]
    [DataRow("tcode-thread://abc#12")]
    [DataRow("file:///tmp/%00bad")]
    public void OtherSchemesAndInvalidTargetsCannotBecomeHostFileReads(string url) =>
        Assert.IsNull(MarkdownFile.Parse(url));

    [TestMethod]
    [DataRow("src/Kind.cs:12:3", "/work/tree", "/work/tree/src/Kind.cs")]
    [DataRow("./src/../Kind.cs:12#L3-L8", "/work/tree", "/work/tree/Kind.cs")]
    [DataRow("Kind.cs#L7-11:3", "/work/tree", "/work/tree/Kind.cs")]
    [DataRow("file://localhost/Users/Test%20User/index.txt#L11", "/work", "/Users/Test User/index.txt")]
    [DataRow("file://nas/team/Reports%201.txt:12", "/work", "//nas/team/Reports 1.txt")]
    [DataRow("file:///C:/Users/Test/Code.cs:29", "/work", @"C:\Users\Test\Code.cs")]
    [DataRow("../docs/README.md#L4", @"C:\repo\src", @"C:\repo\docs\README.md")]
    [DataRow(@"D:\media\foo%20bar.png", "/work/tree", @"D:\media\foo bar.png")]
    [DataRow(@"\\nas\team\file.txt", "/work", @"\\nas\team\file.txt")]
    [DataRow("~/.config/README.txt", "/work", "/user/.config/README.txt")]
    [DataRow("file.txt:invalid", "/work", null)]
    public void RelativeTargetsResolveOnTheRemoteOperatingSystem(string url, string cwd, string? expected) =>
        Assert.AreEqual(expected, MarkdownFile.Parse(url)?.Resolve(cwd, "/user", false));

    [TestMethod]
    public void ALocalFilenameWithLocationCharactersTakesPrecedenceOverStrippingASuffix()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-links-");
        try
        {
            var path = Path.Combine(directory.FullName, "notes#L1");
            File.WriteAllText(path, "named literally");
            Assert.AreEqual(path, MarkdownFile.Parse("notes#L1")?.Resolve(directory.FullName, null, true));
            Assert.AreEqual(path, MarkdownFile.Parse("notes#L1:11:2")?.Resolve(directory.FullName, null, true));
            Assert.AreEqual(path, MarkdownFile.Parse(new Uri(path).AbsoluteUri)?.Resolve("", null, true));
            Assert.AreEqual(path, MarkdownFile.Parse("~/notes#L1")?.Resolve("", directory.FullName, true));
            Assert.IsNull(MarkdownFile.Parse("~/notes#L1")?.Resolve("", null, false));
        }
        finally { directory.Delete(true); }
    }
}
