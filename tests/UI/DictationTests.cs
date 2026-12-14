namespace Tcode.Tests;

[TestClass]
public sealed class DictationTests
{
    [TestMethod]
    public void APartialResultReplacesOnlyTheSelectedPhraseAndFollowsEditsBeforeIt()
    {
        var range = new DictationRange("Prefix old suffix", (10, 7));
        var hypothesis = range.Revise("Prefix old suffix", "new", false);
        Assert.AreEqual(("Prefix new suffix", 10), hypothesis);
        Assert.AreEqual(("My Prefix news suffix", 14), range.Revise("My Prefix new suffix", "news", true));
        Assert.AreEqual(("My Prefix news today suffix!", 20), range.Revise("My Prefix news suffix!", " today", true));
    }

    [TestMethod]
    public void EditingTheRecognizedRangeStopsRevisionsBeforeTheyReplaceUserInput()
    {
        var range = new DictationRange("🔊", (2, 2));
        Assert.AreEqual(("🔊你好", 4), range.Revise("🔊", "你好", false));
        Assert.IsNull(range.Revise("🔊你很好", "你好世界", true));
    }

    [TestMethod]
    public void RevisionsMayShrinkAndAnEmptyHypothesisOnlyClearsUnsettledText()
    {
        var range = new DictationRange("", (0, 0));
        Assert.AreEqual(("東京", 2), range.Revise("", "東京", true));
        Assert.AreEqual(("東京都内", 4), range.Revise("東京", "都内", false));
        Assert.AreEqual(("東京都", 3), range.Revise("東京都内", "都", false));
        Assert.AreEqual(("東京", 2), range.Revise("東京都", "", false));
    }
}
