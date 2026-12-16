using System.Text.Json.Nodes;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ResetSettingsTests
{
    [TestMethod]
    public async Task RestoringDefaultsKeepsAccountsInstalledAgentsFavoritesAndNavigationAcrossRestart()
    {
        using var profile = new TemporaryProfile();
        var retained = JsonNode.Parse("""
            {
              "providers": { "codex": { "binary_path": "/custom/codex", "env": [
                { "name": "LOCAL_TEST", "value": "preserved", "sensitive": true }
              ] } },
              "profiles": { "work": { "kind": "claude_code", "display_name": "Work" } },
              "acp_agents": { "local": { "name": "Local", "version": "1.2.3" } },
              "favorite_models": [{ "provider": "codex", "model": "gpt-5.4" }],
              "sidebar_layout": "grouped", "project_sort": "name_asc",
              "collapsed_projects": ["project"], "sidebar_collapsed": true,
              "last_visited": { "session": 42 }, "future_key": { "kept": true }
            }
            """)!.AsObject();
        var saved = retained.DeepClone().AsObject();
        saved["word_wrap_diffs"] = true;
        saved["theme_mode"] = "dark";
        saved["language"] = "ja";
        saved["browser"] = new JsonObject { ["home_url"] = "https://example.com" };
        saved["title_generation"] = new JsonObject { ["provider"] = "codex", ["model"] = "gpt-5.4" };
        saved["new_project_dir"] = profile.Root;
        File.WriteAllText(Path.Combine(profile.Root, "settings.json"), saved.ToJsonString());
        await using (var host = new HostRuntime(profile.Root))
        {
            await ProfileStore.OpenAsync(host);
            host.Register(new PreferencesModule());
            await host.InvokeAsync(HostPeer.Local, "command", "reset_settings", new());
        }
        await using var next = new HostRuntime(profile.Root);
        await ProfileStore.OpenAsync(next);
        var settings = next.Settings;
        Assert.IsFalse((bool)settings["word_wrap_diffs"]!);
        Assert.AreEqual("system", (string?)settings["theme_mode"]);
        Assert.IsNull(settings["language"]);
        Assert.IsNull(settings["browser"]?["home_url"]);
        Assert.IsNull(settings["title_generation"]);
        Assert.IsNull(settings["new_project_dir"]);
        foreach (var (key, value) in retained) Assert.IsTrue(JsonNode.DeepEquals(value, settings[key]), key);
    }
}
