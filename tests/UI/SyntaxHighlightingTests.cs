namespace Tcode.Tests;

[TestClass]
public sealed class SyntaxHighlightingTests
{
    [TestMethod]
    public async Task FileExtensionsAndFencesShareMultilineCommentStateAndUtf16Offsets()
    {
        const string source = "/* 🙂\n続き */ public int Count = 3;";
        var file = await SyntaxHighlighting.Highlight(source, "cs", true, default);
        var fence = await SyntaxHighlighting.Highlight(source, "C#", true, default);
        Assert.IsTrue(file.Length > 3);
        CollectionAssert.AreEqual(file, fence);
        Assert.AreEqual(source.Length, file[^1].End);
        Assert.IsNotNull(file[0].Color);
        var continuation = file.First(run => run.End > source.IndexOf('続'));
        var keyword = file.First(run => run.End > source.IndexOf("public", StringComparison.Ordinal));
        Assert.AreEqual(file[0].Color, continuation.Color);
        Assert.AreNotEqual(file[0].Color, keyword.Color);
        var light = await SyntaxHighlighting.Highlight(source, "csharp", false, default);
        Assert.AreNotEqual(continuation.Color, light[0].Color);
    }

    [TestMethod]
    public async Task UnrecognizedLanguagesKeepTheLiteralText()
    {
        var runs = await SyntaxHighlighting.Highlight("let x = 1", "unrecognized language", true, default);
        Assert.AreEqual(0, runs.Length);
    }
}
