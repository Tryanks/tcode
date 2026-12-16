using Fuju;
using System.Collections.Frozen;
using System.Globalization;
using YamlDotNet.Core;
using YamlDotNet.Core.Events;

namespace Tcode;

internal sealed class Locale
{
    private static readonly Lazy<FrozenDictionary<string, string>> English = new(() => Load("en"));
    private static readonly Lazy<FrozenDictionary<string, string>> Chinese = new(() => Load("zh-CN"));
    private static readonly Lazy<FrozenDictionary<string, string>> Japanese = new(() => Load("ja"));

    private static readonly Lazy<ControlStrings> ChineseControls = new(() => BuildControls(Chinese.Value));
    private static readonly Lazy<ControlStrings> JapaneseControls = new(() => BuildControls(Japanese.Value));
    private readonly string code;

    private static string SystemLanguage =>
#if TCODE_BROWSER
        BrowserSession.Language ?? CultureInfo.CurrentUICulture.Name;
#else
        CultureInfo.CurrentUICulture.Name;
#endif

    internal Locale(string? language = null)
    {
        var choice = language is "en" or "zh-CN" or "ja" ? language : SystemLanguage;
        code = choice.Split('-', '_')[0].ToLowerInvariant();
        Strings = code switch
        {
            "zh" => Chinese.Value,
            "ja" => Japanese.Value,
            _ => English.Value
        };
    }

    internal ControlStrings Controls => code switch
    {
        "zh" => ChineseControls.Value,
        "ja" => JapaneseControls.Value,
        _ => ControlStrings.English
    };

    internal IReadOnlyDictionary<string, string> Strings { get; }
    internal string Get(string key) => Strings.GetValueOrDefault(key) ?? English.Value.GetValueOrDefault(key, key);

    internal string PluginSummary(int accounts, int plugins)
    {
        string Count(string noun, int count) => Get("providers.plugins." + noun + (count == 1 ? "_one" : "_many"))
            .Replace("%{count}", count.ToString(CultureInfo.CurrentCulture));
        return Count("account_count", accounts) + " · " + Count("plugin_count", plugins);
    }

    internal string FromEnglish(string key, string source)
    {
        if (source.Length == 0) return source;
        if (English.Value.GetValueOrDefault(key) == source) return Get(key);
        for (int variant = 1; ; variant++)
        {
            string candidate = key + "." + variant;
            if (!English.Value.TryGetValue(candidate, out var english)) return source;
            if (english == source) return Get(candidate);
        }
    }

    internal string OptionName(string label)
    {
        if (label.Length == 0 || ReferenceEquals(Strings, English.Value)) return label;
        var slug = string.Create(label.Length, label, static (span, source) =>
        {
            for (var i = 0; i < source.Length; i++)
                span[i] = char.IsAsciiLetterOrDigit(source[i]) ? char.ToLowerInvariant(source[i]) : '_';
        });
        return FromEnglish("harness_options." + slug, label);
    }

    private static ControlStrings BuildControls(IReadOnlyDictionary<string, string> source) => new()
    {
        Close = source["controls.close"],
        CloseTab = source["controls.close_tab"],
        AddNewTab = source["controls.add_new_tab"],
        ScrollTabListBackward = source["controls.scroll_tab_list_backward"],
        ScrollTabListForward = source["controls.scroll_tab_list_forward"],
        Delete = source["controls.delete"],
        Cut = source["edit_menu.cut"],
        Copy = source["edit_menu.copy"],
        Paste = source["edit_menu.paste"],
        Undo = source["controls.undo"],
        SelectAll = source["edit_menu.select_all"],
        ShowPassword = source["controls.show_password"],
        ToggleOn = source["controls.toggle_on"],
        ToggleOff = source["controls.toggle_off"],
        ToggleSwitchRole = source["controls.toggle_switch_role"],
        ProgressBusy = source["controls.progress_busy"],
        ProgressPaused = source["controls.progress_paused"],
        ProgressError = source["controls.progress_error"],
        SortedAscending = source["controls.sorted_ascending"],
        SortedDescending = source["controls.sorted_descending"],
        Back = source["controls.back"],
        Settings = source["controls.settings"],
        NavigationToggle = source["controls.navigation_toggle"],
        Search = source["controls.search"],
        More = source["controls.more"],
        Increase = source["controls.increase"],
        Decrease = source["controls.decrease"],
        First = source["controls.first"],
        Previous = source["controls.previous"],
        Next = source["controls.next"],
        Last = source["controls.last"],
        Page = source["controls.page"],
        Of = source["controls.of"],
        Clear = source["controls.clear"],
        Minimize = source["controls.minimize"],
        Maximize = source["controls.maximize"],
        Restore = source["controls.restore"],
        ZoomIn = source["controls.zoom_in"],
        ZoomOut = source["controls.zoom_out"],
        SemanticZoomRole = source["controls.semantic_zoom_role"],
        Accept = source["controls.accept"],
        PickADate = source["controls.pick_adate"],
        ColorSpectrum = source["controls.color_spectrum"],
        ColorPreview = source["controls.color_preview"],
        Hex = source["controls.hex"],
        Hue = source["controls.hue"],
        Red = source["controls.red"],
        Green = source["controls.green"],
        Blue = source["controls.blue"],
        Alpha = source["controls.alpha"],
    };

    private static FrozenDictionary<string, string> Load(string name)
    {
        using var stream = typeof(Locale).Assembly.GetManifestResourceStream("Tcode.Locale." + name)
            ?? throw new InvalidOperationException($"Missing Tcode locale {name}");
        using var reader = new StreamReader(stream);
        var yaml = new Parser(reader);
        yaml.Consume<StreamStart>();
        yaml.Consume<DocumentStart>();
        var strings = new Dictionary<string, string>(StringComparer.Ordinal);
        ReadMapping(yaml, "", strings);
        return strings.ToFrozenDictionary(StringComparer.Ordinal);
    }

    private static void ReadMapping(IParser yaml, string prefix, Dictionary<string, string> strings)
    {
        yaml.Consume<MappingStart>();
        while (!yaml.TryConsume<MappingEnd>(out _))
        {
            var key = prefix + yaml.Consume<Scalar>().Value;
            if (yaml.TryConsume<Scalar>(out var value)) strings.Add(key, value.Value);
            else ReadMapping(yaml, key + ".", strings);
        }
    }
}
