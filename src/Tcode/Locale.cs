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

    internal Locale(string? language = null)
    {
        var choice = language is null or "" or "system" ? CultureInfo.CurrentUICulture.Name : language;
        Strings = choice.Split('-', '_')[0].ToLowerInvariant() switch
        {
            "zh" => Chinese.Value,
            "ja" => Japanese.Value,
            _ => English.Value
        };
    }

    internal IReadOnlyDictionary<string, string> Strings { get; }
    internal string Get(string key) => Strings.GetValueOrDefault(key) ?? English.Value.GetValueOrDefault(key, key);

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
