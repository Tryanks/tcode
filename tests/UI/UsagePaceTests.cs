namespace Tcode.Tests;

[TestClass]
public sealed class UsagePaceTests
{
    [TestMethod]
    public void PaceUsesTheBudgetBeforeResetAndLeavesExpiredWindowsUnmarked()
    {
        var target = Workspace.UsageTarget(10800, 300, 1);
        Assert.AreEqual(50d, target);
        Assert.AreEqual("ahead", Workspace.PaceLabel(60, target));
        Assert.AreEqual("even", Workspace.PaceLabel(55, target));
        Assert.AreEqual("under", Workspace.PaceLabel(44, target));
        Assert.IsNull(Workspace.PaceLabel(100, target));
        Assert.AreEqual(100d, Workspace.UsageTarget(3600, 300, 1));
        Assert.IsNull(Workspace.UsageTarget(0, 300, 1));
        Assert.IsNull(Workspace.UsageTarget(100, 300, 5));
    }
}
