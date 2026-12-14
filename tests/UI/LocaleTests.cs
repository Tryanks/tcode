using System.Globalization;
using System.Text.RegularExpressions;

namespace Tcode.Tests;

[TestClass]
public sealed class LocaleTests
{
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
            Assert.AreEqual("Copy", new Locale("de").Get("edit_menu.copy"));
        }
        finally { CultureInfo.CurrentUICulture = previous; }
    }
}
