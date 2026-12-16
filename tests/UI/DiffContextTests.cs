namespace Tcode.Tests;

[TestClass]
public sealed class DiffContextTests
{
    private const string Patch = "@@ -51,1 +51,1 @@\n-line 51\n+edited";
    private static readonly string Before = string.Join("\r\n", Enumerable.Range(1, 120).Select(line => "line " + line)) + "\r\n";
    private static readonly string After = Before.Replace("line 51", "edited");

    [TestMethod]
    public void LeadingAndTrailingGapsExpandInBothDirectionsWithoutDuplicateRows()
    {
        var revealed = new Dictionary<string, DiffDocument.Reveal>();
        DiffDocument Build() => new("page", Patch, Before, After, false, revealed);
        var file = Build();
        Assert.AreEqual(2, file.Lines.Count);
        var top = file.Parts.First().Hidden!;
        var bottom = file.Parts.Last().Hidden!;
        Assert.IsTrue(top.Expandable);
        Assert.AreEqual(50, top.Count);
        Assert.AreEqual(69, bottom.Count);
        revealed[top.Key] = default(DiffDocument.Reveal).Extend(-1);
        file = Build();
        Assert.AreEqual(31, file.Lines[0].New);
        Assert.AreEqual("line 31", file.Lines[0].Source(false));
        revealed[top.Key] = revealed[top.Key].Extend(1);
        file = Build();
        Assert.AreEqual(10, file.Parts.Single(part => part.Hidden?.Key == top.Key).Hidden!.Count);
        Assert.AreEqual(1, file.Lines[0].New);
        Assert.IsNull(UnifiedDiff.Select(file.Lines, false, 20, 31));
        revealed[top.Key] = revealed[top.Key].Extend(0);
        revealed[bottom.Key] = default(DiffDocument.Reveal).Extend(0);
        file = Build();
        Assert.AreEqual(121, file.Lines.Count);
        Assert.AreEqual(120, file.Lines[^1].New);
        Assert.AreEqual("line 50\nedited\nline 52", UnifiedDiff.Select(file.Lines, false, 50, 52)?.Source);
        Assert.AreEqual("line 50\nline 51\nline 52", UnifiedDiff.Select(file.Lines, true, 50, 52)?.Source);
    }

    [TestMethod]
    public void MissingOrChangedSourcesNeverSupplyUnverifiedContext()
    {
        var empty = new Dictionary<string, DiffDocument.Reveal>();
        var file = new DiffDocument("page", Patch, null, Before, false, empty);
        Assert.IsTrue(file.Mismatch);
        Assert.IsFalse(file.Parts.First().Hidden?.Expandable);
        file = new("page", Patch, null, null, false, empty);
        Assert.IsFalse(file.Parts.First().Hidden?.Expandable);
        file = new("page", Patch, null, After, false, empty);
        Assert.IsTrue(file.Parts.First().Hidden?.Expandable);
        Assert.IsTrue(file.Parts.Last().Hidden?.Expandable);
    }
}
