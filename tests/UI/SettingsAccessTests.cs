using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Testing;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class SettingsAccessTests
{
    [TestMethod]
    public void SpaceAndViewOnlyMembersSeeGeneralAndArchiveWithoutMachineEditors()
    {
        foreach (var access in new[] { new SettingsAccess(true, false, true, true, false, true),
            new SettingsAccess(true, false, false, true, true, false) })
        {
            Assert.IsTrue(access.Includes("settings.general"));
            Assert.IsTrue(access.Includes("settings.archived"));
            foreach (var key in new[] { "settings.spaces", "settings.remote", "settings.threads", "settings.machine_spaces",
                "settings.control", "settings.group", "settings.maintenance", "settings.plugins", "control.title" })
                Assert.IsFalse(access.Includes(key), key);
        }
        Assert.IsFalse(default(SettingsAccess).Includes("settings.archived"));
    }

    [TestMethod]
    public void DeviceHostingIsDistinctFromTheSpacesOfTheConnectedMachine()
    {
        var local = new SettingsAccess(true, true, true, false, false, false);
        var desktop = local with { Remote = true };
        var phone = desktop with { DesktopHosting = false };
        var web = phone with { Browser = true };
        foreach (var access in new[] { local, desktop, web }) Assert.IsTrue(access.Includes("settings.spaces"));
        Assert.IsFalse(local.Includes("settings.machine_spaces"));
        Assert.IsTrue(desktop.Includes("settings.machine_spaces"));
        Assert.IsTrue(phone.Includes("settings.machine_spaces"));
        Assert.IsFalse(phone.Includes("settings.spaces"));
        Assert.IsFalse(phone.Includes("settings.remote"));
        Assert.IsTrue(desktop.Includes("settings.traverse"));
        Assert.IsFalse(web.Includes("settings.traverse"));
        Assert.IsFalse(web.Includes("settings.browser"));
        Assert.IsFalse(phone.AdvancedExpanded);
        Assert.IsFalse(web.AdvancedExpanded);
        Assert.IsTrue(local.AdvancedExpanded);
        Assert.IsTrue((desktop with { LocalPermissions = true }).AdvancedExpanded);
    }

    [TestMethod]
    public void SwitchingConnectedWorkspacesKeepsTheSectionAndSkipsAnOfflineDestination()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-settings-views-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"), """{"language":"en"}""");
            var selected = new Signal<int>(0);
            Workspace[] views = [];
            Workspace Create(int index, string name) => new("", () => { }, () => selected.Value == index)
            {
                HostLabel = () => name,
                ProjectPickerHosts = () => views,
                ActivateForNotification = () => selected.Value = index
            };
            views = [Create(0, "First view"), Create(1, "Second view")];
            using var app = UITest.Mount(() => Stack(views[0].Visible(() => selected.Value == 0),
                views[1].Visible(() => selected.Value == 1)).AlignItems(Align.Stretch), new Size(1320, 940));
            try
            {
                bool Has(string id) => app.TryFind(n => n.TestIdentifier == id && n.IsMounted && n.IsVisible) != null;
                Node Click(string id)
                {
                    Node? target = null;
                    app.RunUntil(() => (target = app.TryFind(n => n.TestIdentifier == id && n.IsMounted &&
                        n.IsVisible && n.Bounds.Width > 0 && n.Bounds.Height > 0)) != null, TimeSpan.FromSeconds(30));
                    var bounds = target!.BoundsInWindow;
                    app.Window.Click(new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2));
                    app.RunUntilIdle();
                    return target;
                }
                try { app.RunUntil(() => views.All(v => v.Online), TimeSpan.FromSeconds(30)); }
                catch (UITestException e)
                {
                    Assert.Fail(e.Message + string.Join("\n", views.Select(v => $"host online={v.Online} error={v.Error}")));
                }
                views[0].Page = "settings";
                Click("settings-nav-threads");
                var anchor = Click("settings-host-selector");
                foreach (var view in views) view.OnSettingsEvent(new JsonObject
                {
                    ["event"] = new JsonObject { ["type"] = "providers_replaced" }
                });
                app.RunUntilIdle();
                Assert.AreSame(anchor, app.FindByTestId("settings-host-selector"));
                app.Click(app.FindByRole(SemanticRole.MenuItemRadio, "Second view"));
                app.RunUntil(() => selected.Value == 1 && views[1].Page == "settings");
                views[0].Page = "threads";
                app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content == "Thread title model"));
                views[0].Online = false;
                app.RunUntil(() => !Has("settings-host-selector"));
                app.Expect("settings-machine-caption").IsVisible();
            }
            finally { foreach (var view in views) app.Await(view.ShutDownForQuit()); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(true);
        }
    }
}
