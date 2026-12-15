using System.Globalization;
using System.Text.RegularExpressions;

namespace Tcode.Tests;

[TestClass]
public sealed class LocaleTests
{
    [TestMethod]
    [DataRow("en", 1, 0, "1 account · 0 plugins")]
    [DataRow("en", 2, 1, "2 accounts · 1 plugin")]
    [DataRow("zh-CN", 1, 1, "1 个账号 · 1 个插件")]
    [DataRow("ja", 2, 1, "2 アカウント · 1 プラグイン")]
    public void PluginSummaryCountsAccountsAndInstallationsIndependently(string language, int accounts, int plugins, string text)
        => Assert.AreEqual(text, new Locale(language).PluginSummary(accounts, plugins));

    [TestMethod]
    [DataRow("zh-CN", "请求批准", "完全访问", "推理强度")]
    [DataRow("ja", "承認を求める", "フルアクセス", "推論")]
    public void OfficialHarnessAndPermissionLabelsTranslateWithoutChangingCustomNames(
        string language, string ask, string full, string reasoning)
    {
        var locale = new Locale(language);
        Assert.AreEqual(ask, locale.OptionName("Ask for approval"));
        Assert.AreEqual(full, locale.OptionName("Full Access"));
        Assert.AreEqual(full, locale.OptionName("Full access"));
        Assert.AreEqual(reasoning, locale.OptionName("Reasoning"));
        Assert.AreEqual("My own option", locale.OptionName("My own option"));
        Assert.AreEqual("Full_access", locale.OptionName("Full_access"));
        Assert.AreEqual("External provider rule", locale.FromEnglish("permission.values.permissions.ask", "External provider rule"));
        var second = new Locale("en").Get("permission.values.permissionMode.default.2");
        Assert.AreEqual(locale.Get("permission.values.permissionMode.default.2"),
            locale.FromEnglish("permission.values.permissionMode.default", second));
    }

    [TestMethod]
    [DataRow("ja")]
    [DataRow("zh-CN")]
    public void CatalogsCoverTheSameControlsAndNamedArguments(string language)
    {
        var english = new Locale("en").Strings;
        var translations = new Locale(language).Strings;
        CollectionAssert.AreEquivalent(english.Keys.ToArray(), translations.Keys.ToArray());
        foreach (var (key, source) in english)
        {
            var target = translations[key];
            CollectionAssert.AreEquivalent(Arguments(source), Arguments(target), key);
        }
        static string[] Arguments(string text) =>
            Regex.Matches(text, @"%\{[\w.]+\}").Select(match => match.Value).Distinct().ToArray();
    }

    [TestMethod]
    public void RegionalPreferencesFollowTheDeviceAndReuseTheParsedCatalog()
    {
        var previous = CultureInfo.CurrentUICulture;
        try
        {
            CultureInfo.CurrentUICulture = CultureInfo.GetCultureInfo("zh-Hans-CN");
            var chinese = new Locale("system");
            Assert.AreSame(chinese.Strings, new Locale("zh_CN").Strings);
            Assert.AreEqual("复制", chinese.Get("edit_menu.copy"));
            Assert.AreEqual("PR #9 不可用", chinese.Get("pull_requests.detail.unavailable_title")
                .Replace("%{pr_title}", "PR").Replace("%{number}", "9"));
            CultureInfo.CurrentUICulture = CultureInfo.GetCultureInfo("ja-JP");
            Assert.AreEqual("コピー", new Locale().Get("edit_menu.copy"));
            Assert.AreEqual("Copy", new Locale("en").Get("edit_menu.copy"));
            Assert.AreEqual("コピー", new Locale("de").Get("edit_menu.copy"));
        }
        finally { CultureInfo.CurrentUICulture = previous; }
    }
}
