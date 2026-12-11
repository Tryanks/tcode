namespace Tcode.Tests;

[TestClass]
public sealed class PairLinksTests
{
    [TestMethod]
    public void AnInvitationCanArriveBeforeTheWindowAndIsDeliveredOnlyOnce()
    {
        var received = new List<string>();
        using var firstWindow = new CancellationTokenSource();
        using var secondWindow = new CancellationTokenSource();
        const string first = "tcode://pair?v=3&first";
        const string second = "tcode://pair?v=3&second";
        PairLinks.Receive(first);
        PairLinks.Listen(received.Add, firstWindow.Token);
        PairLinks.Receive("https://pair/?ignore");
        PairLinks.Receive("tcode://other/?ignore");
        PairLinks.Receive("tcode://pair?" + new string('x', 1024));
        firstWindow.Cancel();
        PairLinks.Receive(second);
        PairLinks.Listen(received.Add, secondWindow.Token);
        CollectionAssert.AreEqual(new[] { first, second }, received);
        secondWindow.Cancel();
    }
}
