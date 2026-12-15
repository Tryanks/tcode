using Fuju;
using Fuju.Accessibility;
using Fuju.Platform;
using Fuju.Theming;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class DeviceSettingsTests
{
    [TestMethod]
    public void SizeAndActiveRouteDetermineTheSameDecisionForImagesAndFiles()
    {
        const int limit = 2 << 20;
        foreach (string? path in new[] { "local", "lan", "direct", "relay", null })
        {
            Assert.AreEqual(AttachmentUpload.Decision.Send, AttachmentUpload.Decide(path, limit, limit));
            Assert.AreEqual(AttachmentUpload.Decision.TooLarge,
                AttachmentUpload.Decide(path, AttachmentUpload.MaximumBytes + 1, long.MaxValue));
            var expected = path switch
            {
                "local" or "lan" => AttachmentUpload.Decision.Send,
                "direct" => AttachmentUpload.Decision.Confirm,
                _ => AttachmentUpload.Decision.Refuse
            };
            Assert.AreEqual(expected, AttachmentUpload.Decide(path, limit + 17, limit));
            Assert.AreEqual(AttachmentUpload.Decision.Send, AttachmentUpload.Decide(path, limit + 17, 3 << 20));
        }
    }

    private static TimelineFixture Open(string? preferences = null)
    {
        var fixture = new TimelineFixture((root, _) =>
        {
            if (preferences != null)
                File.WriteAllText(Path.Join(Path.GetDirectoryName(root), "mobile.json"), preferences);
        }, ("active", ["""{"type":"item_completed","id":"x","content":{"kind":"assistant_message","text":"Hi"}}"""]));
        fixture.Shell.Page = "settings";
        fixture.App.RunUntilIdle();
        return fixture;
    }

    [TestMethod]
    public void LimitShowsTheValueActuallyUsedAfterTypingClearingSteppingAndResetting()
    {
        using var fixture = Open("""{"language":"en","remote_attachment_limit_mib":0}""");
        var app = fixture.App;
        var field = (TextEditorNode)app.FindByTestId("device-attachment-limit");
        Assert.AreEqual(0u, DevicePreferences.RemoteAttachmentLimit);
        Assert.AreEqual("0", field.Text);
        app.Click(field);
        app.Press(Key.ArrowUp);
        Assert.AreEqual(1u, DevicePreferences.RemoteAttachmentLimit);
        void Commit(string text, uint expected)
        {
            app.Fill(field, text);
            app.Press(Key.Enter);
            app.RunUntilIdle();
            Assert.AreSame(field, app.FindByTestId("device-attachment-limit"));
            Assert.AreEqual(expected, DevicePreferences.RemoteAttachmentLimit, text);
            Assert.AreEqual(expected.ToString(), field.Text, text);
        }
        Commit("12", 12);
        Commit("", 12);
        Commit("0", 12);
        Commit("-1", 12);
        Commit("12.5", 12);
        Commit("garbage", 12);
        Commit("4294967296", 12);
        Commit("4294967295", uint.MaxValue);
        app.Press(Key.ArrowUp);
        Assert.AreEqual(uint.MaxValue, DevicePreferences.RemoteAttachmentLimit);
        app.Press(Key.ArrowDown);
        Assert.AreEqual(uint.MaxValue - 1, DevicePreferences.RemoteAttachmentLimit);
        app.Fill(field, "7");
        app.Click(app.FindByLabel("Device name"));
        Assert.AreEqual(7u, DevicePreferences.RemoteAttachmentLimit);
        app.Click("device-limit-reset");
        app.RunUntil(() => field.Text == "2");
        Assert.IsNull(DevicePreferences.Read("remote_attachment_limit_mib"));
    }

    [TestMethod]
    public void DeviceNameFollowsExternalUpdatesWithoutReplacingPendingEditsAndResetsWhenCleared()
    {
        using var fixture = Open();
        var app = fixture.App;
        var name = (TextEditorNode)app.FindByLabel("Device name");
        DevicePreferences.Save("First", "device_name");
        app.RunUntil(() => name.Text == "First");
        app.Fill(name, "  Updated  ");
        DevicePreferences.Save("Someone else", "device_name");
        app.RunUntilIdle();
        Assert.AreEqual("  Updated  ", name.Text);
        app.Press(Key.Enter);
        Assert.AreEqual("Updated", name.Text);
        Assert.AreEqual("Updated", (string?)DevicePreferences.Read("device_name"));
        app.Fill(name, "   ");
        app.Click("device-attachment-limit");
        Assert.IsNull(DevicePreferences.Read("device_name"));
        Assert.AreEqual(Environment.MachineName, name.Text);
        DevicePreferences.Save("Second", "device_name");
        app.RunUntil(() => name.Text == "Second");
        app.Click("device-name-reset");
        Assert.AreEqual(Environment.MachineName, name.Text);
        Assert.IsNull(DevicePreferences.Read("device_name"));
    }

    [TestMethod]
    public void NotificationSwitchSupportsItsTrackLabelAndResetWithoutDoubleActivation()
    {
        using var fixture = Open();
        var app = fixture.App;
        const string label = "System notifications";
        app.Click(app.FindByRole(SemanticRole.Switch, label));
        app.RunUntil(() => (bool?)DevicePreferences.Read("system_notifications") == true);
        fixture.ClickText(label);
        app.RunUntil(() => (bool?)DevicePreferences.Read("system_notifications") == false);
        fixture.ClickText(label);
        app.Click("device-notifications-reset");
        app.RunUntil(() => (bool?)DevicePreferences.Read("system_notifications") == false);
    }

    [TestMethod]
    public void OpenPaletteAndPermissionsFollowTheDeviceLanguageWithoutLosingTheQuery()
    {
        using var ui = new ThreadSidebar(new Size(1480, 960));
        ui.Ready();
        ui.Open("a", "North");
        var app = ui.App;
        app.Click("sidebar-search");
        ui.Wait(() => ui.Has("palette-query"));
        app.Type("North");
        DevicePreferences.Save("ja", "language");
        var japanese = new Locale("ja");
        ui.Wait(() => ControlStrings.Current.Copy == japanese.Get("edit_menu.copy"));
        var query = (TextEditorNode)app.FindByTestId("palette-query");
        Assert.AreEqual("North", query.Text);
        Assert.AreSame(query, app.Host.AppWindow.FocusedNode);
        Assert.AreEqual(japanese.Get("palette.placeholder"), query.PlaceholderText);
        Assert.IsNotNull(app.Within("command-palette").FindByText(japanese.Get("palette.navigate")));
        Assert.IsNotNull(app.Within("command-palette").FindByText(japanese.Get("palette.threads")));
        app.Press(Key.Escape);
        ui.Wait(() => ui.Has("composer-permissions"));
        app.Click("composer-permissions");
        DevicePreferences.Save("zh-CN", "language");
        var chinese = new Locale("zh-CN");
        ui.Wait(() => ControlStrings.Current.Copy == chinese.Get("edit_menu.copy"));
        Assert.IsNotNull(app.FindByRole(SemanticRole.Dialog, chinese.Get("permission.controls.permissions")));
        Assert.IsNotNull(app.Within("permission-options").FindByText(chinese.Get("permission.recommended")));
        app.Press(Key.Escape);
        Assert.IsFalse(ui.Has("permission-options"));
    }

    [TestMethod]
    public void LanguageAndThemePickersApplyToTheOpenWindowAndSurviveNewHostSnapshots()
    {
        using var fixture = Open();
        var app = fixture.App;
        void Choose(string key, string name, string value)
        {
            app.Click("device-" + key);
            app.Click(app.FindByText(name));
            app.RunUntil(() => DevicePreferences.Read(key)?.ToString() == value);
            app.RunUntilIdle();
        }
        Choose("appearance", "Dark", "dark");
        Assert.AreEqual(ThemeMode.Dark, AppTheme.Mode);
        Choose("appearance", "Light", "light");
        Assert.AreEqual(ThemeMode.Light, AppTheme.Mode);
        Choose("appearance", "System default", "system");
        Assert.AreEqual(ThemeMode.System, AppTheme.Mode);
        foreach (var (name, code) in new[] { ("简体中文", "zh-CN"), ("日本語", "ja"), ("English", "en") })
        {
            Choose("language", name, code);
            var locale = new Locale(code);
            Assert.AreSame(locale.Controls, ControlStrings.Current);
            Assert.AreEqual(locale.Get("edit_menu.copy"), ControlStrings.Current.Copy);
            Assert.AreEqual(locale.Get("controls.increase"), ControlStrings.Current.Increase);
            var title = locale.Get("settings.device_name.title");
            Assert.IsNotNull(app.FindByLabel(title));
            app.Await(fixture.Shell.SendCommand("patch_settings", new()
            {
                ["patch"] = new System.Text.Json.Nodes.JsonObject { ["type"] = "skip_delete_confirmation", ["content"] = true }
            }));
            app.RunUntilIdle();
            Assert.AreEqual(code, DevicePreferences.Read("language")?.ToString());
        }
    }
}
