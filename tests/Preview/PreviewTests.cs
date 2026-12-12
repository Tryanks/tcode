using Fuju;
using Fuju.Input;
using Fuju.Testing;
using Fuju.WebView;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass]
public sealed class PreviewTests
{
    [TestMethod]
    public void RemotePreviewOpensOnlyExplicitWebAddressesOnTheViewingPlatform()
    {
        using var preview = new PreviewPage(false);
        using var ui = UITest.Mount(preview.Build, new Size(340, 540));
        var address = ui.FindByLabel("Preview address");
        foreach (string rejected in new[] { "file:///tmp/private", "mailto:person@example.org",
                     "https://user:password@example.org/", "data:text/plain,abc", "//example.org/" })
        {
            ui.Fill(address, rejected);
            ui.Click(ui.FindByText("Open in new tab"));
            Assert.IsEmpty(ui.Platform.OpenedUris);
        }

        ui.Fill(address, "localhost:5173/hello?mode=test#footer");
        Assert.IsEmpty(ui.Platform.OpenedUris);
        ui.Press(Key.Enter);
        Assert.AreEqual("http://localhost:5173/hello?mode=test#footer", ui.Platform.OpenedUris.Single().AbsoluteUri);
        Assert.IsEmpty(ui.FindAll<WebViewNode>());
    }

    [TestMethod]
    public void PreviewRemembersTheAddressAcrossNavigationWithoutOpeningItAgain()
    {
        var visible = new Signal<bool>(true);
        using var preview = new PreviewPage(true);
        using var ui = UITest.Mount(() => Column(Show(() => visible.Value, preview.Build)), new Size(680, 480));
        ui.Fill(ui.FindByLabel("Preview address"), "https://example.com/test");
        ui.Click(ui.FindByText("Open in browser"));
        visible.Value = false;
        ui.RunUntilIdle();
        visible.Value = true;
        ui.RunUntilIdle();
        Assert.AreEqual("https://example.com/test", ((TextEditorNode)ui.FindByLabel("Preview address")).Text);
        Assert.AreEqual(1, ui.Platform.OpenedUris.Count);
    }
}
