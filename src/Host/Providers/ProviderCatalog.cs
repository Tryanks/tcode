using System.Text.Json.Nodes;
using Tcode.Host.Providers;

namespace Tcode.Host;

internal interface IProviderCatalog
{
    CatalogStore Catalog { get; }
}

public static class ProviderCatalog
{
    public static JsonArray Models(IProviderRuntime runtime, string provider, string? profileId, string? acpAgentId)
    {
        var catalog = ((IProviderCatalog)runtime).Catalog;
        if (provider == "acp") return catalog.AcpModels.ObjectArray(acpAgentId);
        var slot = profileId ?? ProviderCapabilities.Builtin(provider);
        if (catalog.Profiles.FirstOrDefault(p => p.Id == slot && p.Kind == provider) is not { } profile) return [];
        var result = catalog.AccountModels[slot] is JsonArray account ? (JsonArray)account.DeepClone()
            : profile.Builtin || profile.AccountAvailable ? catalog.Models.ObjectArray(provider) : new JsonArray();
        if (provider == "claude_code" && result.Count == 0 && (profile.Builtin || profile.AccountAvailable))
            result = ClaudeModels.Bundled.List(null);
        foreach (var custom in profile.Settings.Strings("custom_models"))
            if (!result.Any(row => row.Text("id") == custom)) result.Add(ProviderJson.ModelSpec(custom, custom, false));
        return result;
    }

    public static JsonArray Commands(IProviderRuntime runtime, string provider, string? profileId, string? acpAgentId)
    {
        var catalog = ((IProviderCatalog)runtime).Catalog;
        string? id = provider == "acp" ? acpAgentId : profileId ?? ProviderCapabilities.Builtin(provider);
        var profile = catalog.Profiles.FirstOrDefault(p => p.Id == id && p.Kind == provider);
        return catalog.Commands.ObjectArray(profile?.Slot);
    }

    public static JsonArray AcpOptions(IProviderRuntime runtime, string acpAgentId)
        => ((IProviderCatalog)runtime).Catalog.AcpDescriptors.ObjectArray(acpAgentId);

    private static JsonArray ObjectArray(this JsonObject values, string? key)
        => key is not null && values[key] is JsonArray rows ? (JsonArray)rows.DeepClone() : new JsonArray();
}
