namespace Tcode.Tests;

[TestClass]
public sealed class PairInviteTests
{
    [TestMethod]
    public void PairingFormAcceptsVersionThreeInvitesAndRejectsInvalidFields()
    {
        const string secret = "AAAAAAAAAAAAAAAAAAAAAA";
        string invite = $"tcode://pair?v=3&id={new string('a', 64)}&secret={secret}&port=49222";
        Assert.IsTrue(PairLinks.CanPair(invite));
        Assert.IsTrue(PairLinks.CanPair(invite + "&traverse=official&traverse=https%3A%2F%2Fexample.invalid&space=lab"));
        Assert.IsTrue(PairLinks.CanPair(invite + "&group=" + secret));
        Assert.IsFalse(PairLinks.CanPair(invite, requireGroup: true));
        Assert.IsTrue(PairLinks.CanPair(invite + "&group=" + secret, requireGroup: true));
        Assert.IsFalse(PairLinks.CanPair(invite + "&space=shared&group=" + secret, requireGroup: true));
        Assert.IsFalse(PairLinks.CanPair("tcode://pair"));
        Assert.IsFalse(PairLinks.CanPair(invite + "&port=1"));
        Assert.IsFalse(PairLinks.CanPair(invite.Replace(secret, secret[..^1] + "B")));
        Assert.IsFalse(PairLinks.CanPair(invite.Replace("49222", "0042")));
        Assert.IsFalse(PairLinks.CanPair(invite + "&traverse=off&traverse=official"));
        Assert.IsFalse(PairLinks.CanPair(invite + "&space=lab&group=" + secret));
    }
}
