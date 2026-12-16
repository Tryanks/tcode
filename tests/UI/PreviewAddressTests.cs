namespace Tcode.Tests;

[TestClass]
public sealed class PreviewAddressTests
{
    [TestMethod]
    [DataRow("5173", "http://localhost:5173/")]
    [DataRow(" localhost:5173/page ", "http://localhost:5173/page")]
    [DataRow("127.0.0.1:5173", "http://127.0.0.1:5173/")]
    [DataRow("[::1]:3000/a", "http://[::1]:3000/a")]
    [DataRow("example.org/notes?next=https://example.net", "http://example.org/notes?next=https://example.net")]
    [DataRow(" https://example.org ", "https://example.org/")]
    public void WebAddressesAreNormalizedForBothDestinations(string input, string expected)
    {
        Assert.AreEqual(expected, Workspace.PreviewLocation(input, false)?.AbsoluteUri);
        Assert.AreEqual(expected, Workspace.PreviewLocation(input, true)?.AbsoluteUri);
    }

    [TestMethod]
    [DataRow("about:blank")]
    [DataRow("data:text/html,%3Ch1%3E")]
    [DataRow("blob:https://example.org/a")]
    public void InlineDocumentsStayInsideTheWebView(string input)
    {
        Assert.IsNotNull(Workspace.PreviewLocation(input, false));
        Assert.IsNull(Workspace.PreviewLocation(input, true));
    }

    [TestMethod]
    [DataRow("0")]
    [DataRow("localhost:99999")]
    [DataRow("file:///tmp/notes")]
    [DataRow("javascript:void(0)")]
    [DataRow("mailto:notes@example.org")]
    [DataRow("   ")]
    public void InvalidAddressesDoNotLaunchAnotherApplication(string input)
    {
        Assert.IsNull(Workspace.PreviewLocation(input, false));
        Assert.IsNull(Workspace.PreviewLocation(input, true));
    }
}
