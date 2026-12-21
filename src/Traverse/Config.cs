using System.Collections;
using System.Globalization;
using System.Net;
using System.Text.Json.Nodes;
using Tomlyn;
using Tomlyn.Model;
using Tomlyn.Serialization;

namespace Tcode.Traverse;

[TomlSerializable(typeof(TomlTable))]
internal partial class ConfigContext : TomlSerializerContext;

internal sealed record Tls(string Mode, IPEndPoint Bind, string Cert, string Key, string? AcmeDirectory, ushort? PublicPort)
{
    internal bool Enabled => Mode != "off";
}

internal sealed record RelaySettings(bool Discovery, IPEndPoint Bind, uint Rate, uint Burst);
internal sealed record Bucket(uint Rate, uint Burst);
internal sealed record StoreSettings(Bucket Put, Bucket Get, TimeSpan Eviction);
internal sealed record RegionSettings(bool Enabled, bool TrustHeaders, uint HomeMilliseconds, uint FarQuota, IPNetwork[] Allowed);
internal sealed record Peer(string Url, ushort? Port, string? Region)
{
    internal JsonObject ToJson()
    {
        var item = new JsonObject { ["url"] = Url };
        if (Port.HasValue) item["quic_port"] = Port.Value;
        if (Region != null) item["region"] = Region;
        return item;
    }
}

internal sealed record Config(string? Hostname, string? Contact, string DataDir, string? Region,
    IPEndPoint HttpBind, bool TrustForwarded, Tls Tls, RelaySettings Relay, StoreSettings Store,
    RegionSettings Lock, IPEndPoint? Metrics, Peer[] Peers)
{
    internal const string Template = """
        hostname = "traverse.example.org"
        contact = "admin@example.org"
        data_dir = "/var/lib/tcode-traverse"
        region = "eu-central"

        [http]
        bind = "[::]:80"
        # Trust only a proxy that overwrites X-Forwarded-For.
        trust_forwarded_for = false

        [tls]
        # letsencrypt, manual, reloading or off
        mode = "letsencrypt"
        bind = "[::]:443"
        cert = ""
        key = ""
        # acme_directory = "https://acme-staging-v02.api.letsencrypt.org/directory"
        # public_port = 443

        [relay]
        # Open this UDP port in addition to the HTTPS listener.
        quic_addr_discovery = true
        quic_bind = "[::]:7842"
        rx_bytes_per_second = 2_000_000
        rx_max_burst_bytes = 4_000_000

        [pkarr]
        put_per_second = 4
        put_burst = 8
        get_per_second = 20
        get_burst = 40
        eviction = "7d"

        [lock]
        enabled = false
        # Trust only a proxy that overwrites both X-TCP-RTT and X-Forwarded-For.
        trust_proxy_headers = false
        home_rtt_max_ms = 80
        far_connection_quota = 64
        allow_cidrs = []

        [metrics]
        bind = "127.0.0.1:9090"

        # [[peers]]
        # url = "https://relay-2.example.org/"
        # quic_port = 7842
        # region = "us-east"
        """;

    internal bool Quic => Tls.Enabled && Relay.Discovery;

    internal Uri PublicBase(IPEndPoint http, int tlsPort)
        => string.IsNullOrEmpty(Hostname) ? new Uri($"http://{http}/") :
            new UriBuilder(Uri.UriSchemeHttps, Hostname, Tls.Enabled ? Tls.PublicPort ?? tlsPort : 443).Uri;

    internal JsonObject Manifest(Uri address, DateTimeOffset updated, ushort quic)
    {
        var relays = new JsonArray(new Peer(address.AbsoluteUri, Quic ? quic : (ushort)0, Region).ToJson());
        foreach (var peer in Peers) relays.Add(peer.ToJson());
        return new JsonObject
        {
            ["version"] = 1,
            ["updatedAt"] = updated.UtcDateTime.ToString("yyyy-MM-dd'T'HH:mm:ss'Z'", CultureInfo.InvariantCulture),
            ["relays"] = relays,
            ["pkarr"] = new JsonArray(new Uri(address, "pkarr").AbsoluteUri)
        };
    }

    internal static Config Dev(string data, string bind)
        => Parse("[tls]\nmode = \"off\"") with { DataDir = Path.GetFullPath(data), HttpBind = Endpoint(bind) };

    private sealed class Fields(string section, TomlTable table)
    {
        internal object? Read(string name)
        {
            if (!table.TryGetValue(name, out var value)) return null;
            table.Remove(name);
            return value;
        }

        internal T? Optional<T>(string name) where T : class
            => Read(name) switch { null => null, T item => item, _ => throw Wrong(name) };
        internal string? Text(string name) => Optional<string>(name);
        internal bool Flag(string name, bool fallback = false)
            => Read(name) switch { null => fallback, bool flag => flag, _ => throw Wrong(name) };
        internal uint Number(string name, uint fallback)
            => Read(name) switch { null => fallback, long item => checked((uint)item), _ => throw Wrong(name) };
        internal ushort? Port(string name)
            => Read(name) switch { null => null, long item => checked((ushort)item), _ => throw Wrong(name) };
        internal Fields Group(string name) => new(name + ".", Optional<TomlTable>(name) ?? new TomlTable());

        internal IEnumerable<T> Items<T>(string name)
        {
            var raw = Read(name);
            if (raw == null) yield break;
            if (raw is not IEnumerable items || raw is string or TomlTable) throw Wrong(name);
            foreach (var item in items) yield return item is T value ? value : throw Wrong(name);
        }

        private InvalidDataException Wrong(string name) => new($"Invalid value for {section}{name}.");

        internal void Check()
        {
            if (table.Count > 0) throw new InvalidDataException($"Unknown setting {section}{table.Keys.First()}.");
        }
    }

    private static IPEndPoint Endpoint(string value)
    {
        if (!IPEndPoint.TryParse(value, out var address) || !value.Contains(':') ||
            address.AddressFamily == System.Net.Sockets.AddressFamily.InterNetworkV6 && !value.Contains("]:"))
            throw new InvalidDataException($"Expected an IP address and port, received {value}.");
        return address;
    }

    private static TimeSpan Duration(string text)
    {
        var value = text.Trim();
        int split = 0;
        while (split < value.Length && char.IsAsciiDigit(value[split])) split++;
        if (!long.TryParse(value.AsSpan(0, split), NumberStyles.None, CultureInfo.InvariantCulture, out long number) || number <= 0)
            throw new InvalidDataException("pkarr.eviction must be a positive duration.");
        return value[split..].Trim() switch
        {
            "" or "s" => TimeSpan.FromSeconds(number),
            "m" => TimeSpan.FromMinutes(number),
            "h" => TimeSpan.FromHours(number),
            "d" => TimeSpan.FromDays(number),
            _ => throw new InvalidDataException("Use s, m, h or d for pkarr.eviction.")
        };
    }

    private static Peer ParsePeer(TomlTable table)
    {
        var fields = new Fields("peers.", table);
        var url = fields.Text("url");
        if (!Uri.TryCreate(url, UriKind.Absolute, out var uri) || uri.Scheme != "https" ||
            uri.UserInfo.Length > 0 || uri.Query.Length > 0 || uri.Fragment.Length > 0)
            throw new InvalidDataException("peers.url must specify a public HTTPS relay.");
        var result = new Peer(uri.AbsoluteUri, fields.Port("quic_port"), fields.Text("region"));
        fields.Check();
        return result;
    }

    internal static Config Parse(string source)
    {
        var root = new Fields("", TomlSerializer.Deserialize(source, ConfigContext.Default.TomlTable) ?? new TomlTable());
        var http = root.Group("http");
        var tls = root.Group("tls");
        var relay = root.Group("relay");
        var store = root.Group("pkarr");
        var policy = root.Group("lock");
        var metrics = root.Group("metrics");
        var config = new Config(root.Text("hostname"), root.Text("contact"),
            Path.GetFullPath(root.Text("data_dir") ?? "/var/lib/tcode-traverse"), root.Text("region"),
            Endpoint(http.Text("bind") ?? "[::]:80"), http.Flag("trust_forwarded_for"),
            new Tls(tls.Text("mode") ?? "letsencrypt", Endpoint(tls.Text("bind") ?? "[::]:443"),
                tls.Text("cert") ?? "", tls.Text("key") ?? "", tls.Text("acme_directory"), tls.Port("public_port")),
            new RelaySettings(relay.Flag("quic_addr_discovery", true), Endpoint(relay.Text("quic_bind") ?? "[::]:7842"),
                relay.Number("rx_bytes_per_second", 2_000_000), relay.Number("rx_max_burst_bytes", 4_000_000)),
            new StoreSettings(new(store.Number("put_per_second", 4), store.Number("put_burst", 8)),
                new(store.Number("get_per_second", 20), store.Number("get_burst", 40)), Duration(store.Text("eviction") ?? "7d")),
            new RegionSettings(policy.Flag("enabled"), policy.Flag("trust_proxy_headers"), policy.Number("home_rtt_max_ms", 80),
                policy.Number("far_connection_quota", 64), policy.Items<string>("allow_cidrs").Select(IPNetwork.Parse).ToArray()),
            metrics.Text("bind") is { } bind ? Endpoint(bind) : null, root.Items<TomlTable>("peers").Select(ParsePeer).ToArray());
        foreach (var group in new[] { root, http, tls, relay, store, policy, metrics }) group.Check();
        config.Validate();
        return config;
    }

    private void Validate()
    {
        if (!string.IsNullOrEmpty(Hostname) && Uri.CheckHostName(Hostname) == UriHostNameType.Unknown)
            throw new InvalidDataException("Invalid public hostname.");
        if (Tls.Mode is not ("off" or "manual" or "reloading" or "letsencrypt"))
            throw new InvalidDataException("Unknown tls.mode.");
        if (Tls.Mode == "letsencrypt" && (string.IsNullOrEmpty(Hostname) || string.IsNullOrWhiteSpace(Contact)))
            throw new InvalidDataException("ACME needs a hostname and contact address.");
        if (Tls.Mode is "manual" or "reloading" && (Tls.Cert.Length == 0 || Tls.Key.Length == 0))
            throw new InvalidDataException("Manual TLS requires tls.cert and tls.key.");
        if (Tls.PublicPort == 0) throw new InvalidDataException("tls.public_port must be positive.");
        if (Store.Put is { Rate: 0 } or { Burst: 0 } || Store.Get is { Rate: 0 } or { Burst: 0 })
            throw new InvalidDataException("pkarr rates and bursts must be positive.");
        if (Relay is { Rate: 0, Burst: > 0 })
            throw new InvalidDataException("relay.rx_max_burst_bytes requires relay.rx_bytes_per_second.");
        if (Lock is { Enabled: true, TrustHeaders: false, FarQuota: 0 })
            throw new InvalidDataException("Without trusted proxy headers a zero far quota denies all clients.");
    }
}
