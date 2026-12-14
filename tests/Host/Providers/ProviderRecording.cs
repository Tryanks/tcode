using System.Text.Json.Nodes;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

internal static class ProviderRecording
{
    internal static SessionBinding Bind(string provider, List<AgentEvent> events, string? resume = null)
    {
        var path = Path.GetTempPath();
        var harness = Harness.Get(provider);
        var profile = new HarnessProfile(harness, harness.Program ?? provider, new JsonObject
        {
            ["home_path"] = path, ["binary_path"] = Path.Combine(path, "unused")
        }, new(), 0);
        var launch = new ProviderLaunch("recording", provider, path, ResumeId: resume);
        return new SessionBinding(launch, profile, profile.Command(new(), path, false), path, default, events.Add, () => { });
    }
}
