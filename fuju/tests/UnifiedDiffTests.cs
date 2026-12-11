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
