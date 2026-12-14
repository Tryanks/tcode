namespace Tcode.Tests;

[TestClass]
public sealed class UnifiedDiffTests
{
    private const string Patch = """
        --- a/name
        +++ b/name
        @@ -3,3 +3,4 @@
         kept
        -old
        +new
        +extra
         tail
        @@ -9 +10 @@
        -gone
        +back
        """;

    [TestMethod]
    public void IgnoringWhitespacePreservesLineAnchorsAcrossOtherEdits()
    {
        var diff = new UnifiedDiff("@@ -9,3 +12,4 @@\n-old()\n- a b\n- c\n+replacement()\n+ab\n+extra()\n+c");
        var code = diff.Lines.Where(line => line.Old.HasValue || line.New.HasValue).ToList();
        var shown = UnifiedDiff.WithoutWhitespaceChanges(code);
        CollectionAssert.AreEqual(new[] { "-old()", "+replacement()", " ab", "+extra()", " c" },
            shown.Select(line => line.Text).ToArray());
        Assert.AreEqual((10, 13), (shown[2].Old, shown[2].New));
        Assert.AreEqual((11, 15), (shown[4].Old, shown[4].New));
        Assert.IsTrue(diff.Range(true, 10, 10, out var original, out _, out _));
        Assert.AreEqual("- a b", original);
    }

    [TestMethod]
    public void WindowsAndUnixLineEndingsProduceTheSameAnchors()
    {
        var linux = new UnifiedDiff(Patch.ReplaceLineEndings("\n"));
        var windows = new UnifiedDiff(Patch.ReplaceLineEndings("\r\n"));
        CollectionAssert.AreEqual(linux.Lines, windows.Lines);
        Assert.AreEqual(linux.SideBySide(), windows.SideBySide());
    }

    [TestMethod]
    public void ReviewSelectionsPreserveTheChosenSideAndCannotBridgeHiddenLines()
    {
        var diff = new UnifiedDiff(Patch);
        Assert.IsTrue(diff.Range(false, 4, 5, out var added, out var first, out var last));
        Assert.AreEqual("+new\n+extra", added);
        Assert.AreEqual("+new", diff.Lines[first].Text);
        Assert.AreEqual("+extra", diff.Lines[last].Text);
        Assert.IsTrue(diff.Range(true, 4, 5, out var removed, out _, out _));
        Assert.AreEqual("-old\n tail", removed);
        Assert.IsFalse(diff.Range(true, 5, 9, out _, out _, out _));
        Assert.IsFalse(diff.Range(false, 0, 1, out _, out _, out _));
    }

    [TestMethod]
    public void SplitColumnsAlignContextAfterUnequalInsertionsAndDeletions()
    {
        var (left, right) = new UnifiedDiff(Patch).SideBySide();
        var oldLines = left.Split(Environment.NewLine);
        var newLines = right.Split(Environment.NewLine);
        Assert.AreEqual(oldLines.Length, newLines.Length);
        int tail = Array.FindIndex(oldLines, s => s.TrimStart() == "5  tail");
        Assert.IsGreaterThan(0, tail);
        Assert.AreEqual("6  tail", newLines[tail].TrimStart());
        Assert.AreEqual("", oldLines[tail - 1]);
        Assert.AreEqual("5 +extra", newLines[tail - 1].TrimStart());
    }
}
