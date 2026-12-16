using System.Collections.Immutable;
using System.Runtime.CompilerServices;
using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed class McpBindings : IAsyncDisposable
{
    private sealed record Launch(McpOffer Offer, string? Brief = null)
    {
        public ImmutableHashSet<string> Requested { get; init; } = [];
    }

    private sealed record Disclosure(string Provider, bool Attached, bool Child, bool Guide, bool Machines,
        Launch? Live, JsonObject? Payload);

    private readonly HostRuntime host;
    private readonly McpGateway gateway;
    private readonly Dictionary<string, Launch> launched = [];
    private readonly ConditionalWeakTable<SessionState, Disclosure> disclosures = new();

    public McpBindings(HostRuntime host, McpDispatch invoke)
    {
        this.host = host;
        gateway = new(host, invoke, ListingRequested);
        host.SettingsChanged += UpdateSettings;
    }

    public async Task<IReadOnlyList<McpEndpoint>> AttachAsync(SessionState session, CancellationToken cancel)
    {
        var offer = McpOffer.For(host, session);
        var endpoints = await gateway.RegisterAsync(session, offer.Servers, cancel);
        launched[session.Id] = new(offer);
        session.Extras.Remove("mcp_servers_attached");
        Changed(session);
        return endpoints;
    }

    public string? Instructions(SessionState session, string? brief)
    {
        if (!launched.TryGetValue(session.Id, out var launch)) return brief;
        if (launch.Brief != brief)
        {
            launched[session.Id] = launch with { Brief = brief };
            Changed(session);
        }
        return launch.Offer.Instructions(brief);
    }

    private void ListingRequested(SessionState session, string server)
    {
        if (!launched.TryGetValue(session.Id, out var launch) || launch.Requested.Contains(server)) return;
        launched[session.Id] = launch with { Requested = launch.Requested.Add(server) };
        Changed(session);
    }

    public void Cancel(string sessionId) => gateway.Cancel(sessionId);

    public void Detach(string sessionId)
    {
        gateway.Revoke(sessionId);
        launched.Remove(sessionId);
        if (host.Sessions.TryGetValue(sessionId, out var session)) Changed(session);
    }

    private void Changed(SessionState session)
    {
        RefreshDisclosure(session);
        host.Invalidate("session_status", session.Id);
    }

    private void UpdateSettings()
    {
        gateway.RefreshPolicy();
        disclosures.Clear();
        foreach (var id in launched.Keys.ToArray())
            if (host.Sessions.TryGetValue(id, out var session)) RefreshDisclosure(session);
        host.Invalidate("session_status");
    }

    public void RefreshDisclosure(SessionState session)
    {
        if (Text(session.Meta["provider"]) is not string provider) return;
        var attached = Flag(session.Extras["mcp_servers_attached"], true);
        var live = launched.GetValueOrDefault(session.Id);
        var child = HasLead(session.Meta);
        var guide = session.Meta["guide_for"] is not null;
        var machines = host.Remote?.HasMachineLink == true;
        if (disclosures.TryGetValue(session, out var prior) &&
            prior.Provider == provider && prior.Attached == attached && prior.Live == live &&
            prior.Child == child && prior.Guide == guide && prior.Machines == machines &&
            ReferenceEquals(prior.Payload, session.Status["injected_tools"])) return;
        if (!attached) gateway.Revoke(session.Id);
        var current = McpOffer.For(host, session);
        if (live is not null)
        {
            var allowed = current.Servers.Select(s => s.Name).ToHashSet();
            current = live.Offer with { Servers = live.Offer.Servers.Where(server => allowed.Contains(server.Name)).ToArray() };
        }
        var payload = current.Disclosure(attached, live?.Brief, live is not null);
        if (attached && live != null && payload?["servers"] is JsonArray servers)
            foreach (var server in servers.OfType<JsonObject>())
                server["listing_requested"] = live.Requested.Contains(server.Required("name"));
        session.Status["injected_tools"] = payload;
        disclosures.AddOrUpdate(session, new(provider, attached, child, guide, machines, live, payload));
    }

    public async ValueTask DisposeAsync()
    {
        host.SettingsChanged -= UpdateSettings;
        launched.Clear();
        disclosures.Clear();
        await gateway.DisposeAsync();
    }
}
