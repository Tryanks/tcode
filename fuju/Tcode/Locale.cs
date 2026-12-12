using System.Globalization;
using YamlDotNet.Core;
using YamlDotNet.Core.Events;

namespace Tcode;

internal sealed class Locale
{
    private readonly Dictionary<string, string> strings = new(StringComparer.Ordinal);

    internal Locale(string? language = null)
    {
        Load("en");
        var choice = (language is null or "" or "system" ? CultureInfo.CurrentUICulture.Name : language).ToLowerInvariant();
        if (choice.StartsWith("zh", StringComparison.Ordinal)) Load("zh-CN");
        if (choice.StartsWith("ja", StringComparison.Ordinal)) Load("ja");
    }

    internal string Get(string key) => strings.GetValueOrDefault(key, key);

    private void Load(string name)
    {
        using var stream = typeof(Locale).Assembly.GetManifestResourceStream("Tcode.Locale." + name)
            ?? throw new InvalidOperationException($"Missing Tcode locale {name}");
        using var reader = new StreamReader(stream);
        var yaml = new Parser(reader);
        yaml.Consume<StreamStart>();
        yaml.Consume<DocumentStart>();
        ReadMapping(yaml, "");
    }

    private void ReadMapping(IParser yaml, string prefix)
    {
        yaml.Consume<MappingStart>();
        while (!yaml.TryConsume<MappingEnd>(out _))
        {
            var key = prefix + yaml.Consume<Scalar>().Value;
            if (yaml.TryConsume<Scalar>(out var value)) strings[key] = value.Value;
            else ReadMapping(yaml, key + ".");
        }
    }
}
