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
