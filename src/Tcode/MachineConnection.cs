using System.Text.Json.Nodes;
using Fuju;

namespace Tcode;

internal sealed record MachineRoute(string Kind, string? Region = null)
{
    internal static MachineRoute From(JsonNode? path)
    {
        if (path == null) return new("offline");
        if ((bool?)path["direct"] == true) return new((bool?)path["lan"] == true ? "lan" : "tunnel");
        if ((bool?)path["probing_direct"] == true) return new("probing_direct");
        if (Uri.TryCreate((string?)path["relay"], UriKind.Absolute, out var relay) && relay.Host.Length > 0)
        {
            const string suffix = ".relay.n0.iroh.link";
            var host = relay.Host.TrimEnd('.');
            var region = host.EndsWith(suffix, StringComparison.Ordinal) ? host[..^suffix.Length] : host;
            return new("relay_region", region);
        }
        return new("relay");
    }

    internal string Label(Locale locale)
        => locale.Get("remote.path." + Kind).Replace("%{region}", Region ?? "");
}

internal static class MachineConnection
{
    internal static string Failure(string error) => error switch
    {
        "AuthenticationRejected" => "authentication_rejected",
        "AccessClosed" => "closed",
        "ProtocolMismatch" => "protocol_mismatch",
        "Host connection closed." => "host_closed",
        _ => "unreachable"
    };

    internal static string Describe(Locale locale, bool online, MachineRoute? route, string? failure)
    {
        if (online)
        {
            var connected = locale.Get("remote.state.connected");
            if (route == null) return connected;
            var path = route.Label(locale);
            return route.Kind == "probing_direct" ? path : path + " · " + connected;
        }
        if (failure == null) return locale.Get("remote.state.reconnecting");
        return locale.Get("remote.path.offline") + " · " + locale.Get("remote.failure." + failure);
    }
}

public sealed partial class Workspace
{
    [State] private partial MachineRoute? ActiveRoute { get; set; }
    [State] private partial string? MachineFailure { get; set; }
    private bool pairedWhileParked;

    internal bool NeedsPairing => !Online && MachineFailure == "authentication_rejected";
    internal string MachineStatus => MachineConnection.Describe(locale, Online, ActiveRoute, MachineFailure);

    internal void PairedAgain()
    {
        if (!IsMounted || Unmounted.IsCancellationRequested || IsLocalHost) return;
        MachineFailure = null;
        failures = 0;
        if (parked) pairedWhileParked = true;
        else _ = Connect();
    }
}
