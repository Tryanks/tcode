using System.Collections.Concurrent;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using static Tcode.Remote.RemoteProtocol;

namespace Tcode.Remote;

internal sealed class TraverseManifest
{
    private const string OfficialUrl = "https://raw.githubusercontent.com/Tryanks/tcode/main/crates/traverse/src/traverse_manifest.json";
    private readonly RemoteDirectory directory;
    private readonly string cacheName;
    private readonly Uri location;
    private sealed record Snapshot(Relay[] Relays, string[] Lookups, string? Revision, long? Fetched, bool Live);

    private volatile Snapshot? current;
    private volatile string? failure;
    internal string Name { get; }
    internal Relay[] Relays => current?.Relays ?? [];
    internal string[] Lookups => current?.Lookups ?? [];
    internal bool NeedsStartup => current == null;
    internal long RefreshAfter { get; private set; }

    internal TraverseManifest(RemoteDirectory directory, string source)
    {
        this.directory = directory;
        if (source == "official")
        {
            Name = source;
            location = new Uri(OfficialUrl);
#if DEBUG
            if (Environment.GetEnvironmentVariable("TCODE_TRAVERSE_MANIFEST_URL") is { } custom) location = new Uri(custom);
#endif
            cacheName = "traverse-manifest-official.json";
            using var resource = typeof(TraverseManifest).Assembly.GetManifestResourceStream("traverse_manifest.json")
                ?? throw new InvalidOperationException("Missing bundled Traverse manifest.");
            current = Parse(JsonNode.Parse(resource)!.AsObject(), null, false);
        }
        else
        {
            if (!ValidUrl(source)) throw new InvalidDataException("Invalid Traverse source.");
            var url = new Uri(source);
            Name = url.AbsoluteUri;
            location = new Uri(url.GetLeftPart(UriPartial.Path).TrimEnd('/') + "/relays.json");
            var hash = 0xcbf29ce484222325UL;
            foreach (byte b in Encoding.UTF8.GetBytes(Name)) hash = unchecked((hash ^ b) * 0x100000001b3UL);
            cacheName = $"traverse-manifest-{hash:x16}.json";
        }
        try
        {
            if (directory.Read(cacheName) is JsonObject file && (long?)file["fetchedAtMs"] is long time
                && file["manifest"] is JsonObject cached)
            {
                var snapshot = Parse(cached, time, false);
                if (current == null || string.CompareOrdinal(snapshot.Revision, current.Revision) >= 0)
                {
                    current = snapshot;
                    RefreshAfter = Math.Min(Now, time / 1000) + 3600;
                }
            }
        }
        catch (Exception e) when (BadManifest(e)) { failure = e.Message; }
    }

    private static bool BadManifest(Exception e) => e is JsonException or IOException or InvalidDataException
        or InvalidOperationException or FormatException or OverflowException or UnauthorizedAccessException;

    private static Snapshot Parse(JsonObject obj, long? time, bool live)
    {
        static string Url(string value) => ValidUrl(value) && new Uri(value) is { Scheme: "https" } valid
            ? valid.AbsoluteUri : throw new InvalidDataException("A Traverse relay or lookup requires an HTTPS URL.");
        if ((int?)obj["version"] != 1 || obj["relays"] is not JsonArray list)
            throw new InvalidDataException("Unsupported Traverse manifest.");
        var relays = list.Select(item =>
        {
            var relay = item as JsonObject ?? throw new InvalidDataException("Invalid relay entry.");
            var port = (ushort?)relay["quic_port"] ?? 7842;
            return new Relay(Url(relay.String("url")), port == 0 ? null : port, (string?)relay["region"]);
        }).ToArray();
        var lookups = obj["pkarr"]?.AsArray().Select(x => Url(x?.GetValue<string>() ?? "")).ToArray() ?? [];
        return new(relays, lookups, (string?)obj["updatedAt"], time, live);
    }

    internal async Task RefreshAsync(CancellationToken cancel)
    {
        try
        {
            using var timeout = Timeout(cancel, 10);
            await using var input = location.IsFile ? File.OpenRead(location.LocalPath)
                : await Traverse.Http.GetStreamAsync(location, timeout.Token).ConfigureAwait(false);
            var data = new byte[1024 * 1024 + 1];
            int count = await input.ReadAtLeastAsync(data, data.Length, false, timeout.Token).ConfigureAwait(false);
            if (count == data.Length) throw new InvalidDataException("Traverse manifest exceeds 1 MiB.");
            var value = JsonNode.Parse(data.AsSpan(0, count)) as JsonObject
                ?? throw new InvalidDataException("Invalid Traverse manifest.");
            var time = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
            current = Parse(value, time, true);
            failure = null;
            directory.Save(cacheName, new JsonObject { ["fetchedAtMs"] = time, ["manifest"] = value });
        }
        catch (Exception e) when (BadManifest(e) || e is HttpRequestException
            || e is OperationCanceledException && !cancel.IsCancellationRequested)
        {
            failure = e.Message;
        }
        RefreshAfter = Now + 3600;
    }

    internal JsonObject Status()
    {
        var snapshot = current;
        var result = new JsonObject
        {
            ["state"] = snapshot == null ? "failed" : snapshot.Live ? "live" : snapshot.Fetched == null ? "bundled" : "cached"
        };
        if (snapshot?.Fetched is long at) result["fetched_unix"] = at / 1000;
        if (failure != null) result["error"] = failure;
        return result;
    }
}

internal sealed class Traverse
{
    internal static readonly HttpClient Http = new(new HttpClientHandler { UseCookies = false })
    {
        DefaultRequestHeaders = { { "User-Agent", "tcode" } },
        Timeout = TimeSpan.FromSeconds(10)
    };

    private readonly TraverseManifest[] manifests;
    private readonly ConcurrentDictionary<string, JsonObject> checks = new();
    private readonly ConcurrentDictionary<string, JsonObject> metrics = new();
    internal Relay[] Relays => manifests.SelectMany(m => m.Relays).DistinctBy(r => r.Url).ToArray();
    private IEnumerable<string> Lookups => manifests.SelectMany(m => m.Lookups).Distinct();

    internal Traverse(RemoteDirectory directory, string[] sources)
    {
        if (sources.Length == 0) sources = ["official"];
        manifests = sources.Where(s => s != "off").Distinct().Take(8)
            .Select(source => new TraverseManifest(directory, source)).ToArray();
    }

    internal static string[] Settings(JsonObject? setting)
    {
        if (setting == null) return [];
        if (setting["sources"] is not JsonArray sources)
            return (string?)setting["mode"] switch
            {
                "off" => ["off"],
                "custom" => [setting.String("url")],
                "official" => [],
                _ => throw new InvalidDataException("Invalid Traverse settings.")
            };
        var names = sources.OfType<JsonObject>().Where(s => (bool?)s["enabled"] == true)
            .Select(s => (string?)s["kind"] == "official" ? "official" : s.String("url")).Distinct().ToArray();
        return names switch { [] => ["off"], ["official"] => [], _ => names };
    }

    internal Task StartupAsync(CancellationToken cancel)
        => Task.WhenAll(manifests.Where(s => s.NeedsStartup).Select(s => s.RefreshAsync(cancel)));

    internal async Task MaintainAsync(IrohEndpoint endpoint, byte[]? publishingKey, Action? changed, CancellationToken cancel)
    {
        if (manifests.Length == 0) return;
        var active = Relays;
        long nextPublish = 0;
        long nextMetrics = 0;
        string? lastRelay = null;
        while (!cancel.IsCancellationRequested)
        {
            try
            {
                var stale = manifests.Where(s => s.RefreshAfter <= Now).ToArray();
                if (stale.Length > 0)
                {
                    await Task.WhenAll(stale.Select(s => s.RefreshAsync(cancel))).ConfigureAwait(false);
                    changed?.Invoke();
                }
                var wanted = Relays;
                if (!active.SequenceEqual(wanted))
                {
                    foreach (var relay in active.ExceptBy(wanted.Select(r => r.Url), r => r.Url))
                        await endpoint.SetRelayAsync(relay, false, cancel).ConfigureAwait(false);
                    foreach (var relay in wanted.Except(active))
                        await endpoint.SetRelayAsync(relay, true, cancel).ConfigureAwait(false);
                    active = wanted;
                    nextPublish = nextMetrics = 0;
                }
                if (publishingKey != null)
                {
                    var relay = endpoint.Address().Relay;
                    if (relay != null && (relay != lastRelay || Now >= nextPublish))
                    {
                        await Task.WhenAll(Lookups.Select(url => PublishAsync(url, endpoint.Id, relay, publishingKey, cancel)))
                            .ConfigureAwait(false);
                        nextPublish = Now + 300;
                        lastRelay = relay;
                        changed?.Invoke();
                    }
                    if (Now >= nextMetrics)
                    {
                        await Parallel.ForEachAsync(active, new ParallelOptions { CancellationToken = cancel,
                            MaxDegreeOfParallelism = 4 }, MeasureAsync).ConfigureAwait(false);
                        nextMetrics = Now + 300;
                        changed?.Invoke();
                    }
                }
            }
            catch (IOException error) { System.Diagnostics.Trace.TraceWarning("Traverse update failed: {0}", error.Message); }
            await Task.Delay(TimeSpan.FromSeconds(5), cancel).ConfigureAwait(false);
        }
    }

    private async ValueTask MeasureAsync(Relay relay, CancellationToken cancel)
    {
        var status = new JsonObject();
        try
        {
            using var timeout = Timeout(cancel);
            using var request = new HttpRequestMessage(HttpMethod.Get, new Uri(new Uri(relay.Url.TrimEnd('/') + "/"), "ping"));
            var started = System.Diagnostics.Stopwatch.GetTimestamp();
            using var response = await Http.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, timeout.Token)
                .ConfigureAwait(false);
            response.EnsureSuccessStatusCode();
            status["latency_ms"] = (long)System.Diagnostics.Stopwatch.GetElapsedTime(started).TotalMilliseconds;
        }
        catch (Exception e) when (e is IOException or HttpRequestException || e is OperationCanceledException && !cancel.IsCancellationRequested)
        {
            status["error"] = e.Message;
        }
        metrics[relay.Url] = status;
    }

    internal JsonArray Status(string? home)
    {
        var statuses = new JsonArray();
        foreach (var manifest in manifests)
        {
            var relays = new JsonArray();
            foreach (var relay in manifest.Relays)
            {
                var status = metrics.TryGetValue(relay.Url, out var info) ? info.DeepClone().AsObject() : new JsonObject();
                status["url"] = relay.Url;
                status["region"] = relay.Region;
                status["home"] = home == relay.Url;
                relays.Add(status);
            }
            var lookups = new JsonArray();
            foreach (var lookup in manifest.Lookups)
                lookups.Add(checks.TryGetValue(lookup, out var info) ? info.DeepClone()
                    : new JsonObject { ["url"] = lookup, ["state"] = "pending" });
            statuses.Add(new JsonObject
            {
                ["source"] = manifest.Name, ["manifest"] = manifest.Status(), ["relays"] = relays, ["lookups"] = lookups
            });
        }
        return statuses;
    }

    private static Uri PkarrUrl(string url, string id) => new(url.TrimEnd('/') + "/" + Pkarr.Address(id));

    private static async Task<(long Micros, DialTarget Target)> ResolveAsync(string url, string id, CancellationToken cancel)
    {
        await using var data = await Http.GetStreamAsync(PkarrUrl(url, id), cancel).ConfigureAwait(false);
        var buffer = new byte[Pkarr.MaxPayload + 1];
        int n = await data.ReadAtLeastAsync(buffer, buffer.Length, false, cancel).ConfigureAwait(false);
        return Pkarr.Read(id, buffer[..n]);
    }

    private async Task PublishAsync(string url, string id, string relay, byte[] key, CancellationToken cancel)
    {
        var status = new JsonObject { ["url"] = url };
        try
        {
            using var bytes = new ByteArrayContent(Pkarr.Create(key, relay, Pkarr.NowMicros));
            using var response = await Http.PutAsync(PkarrUrl(url, id), bytes, cancel).ConfigureAwait(false);
            response.EnsureSuccessStatusCode();
            await Task.Delay(TimeSpan.FromSeconds(5), cancel).ConfigureAwait(false);
            var (micros, target) = await ResolveAsync(url, id, cancel).ConfigureAwait(false);
            if (Pkarr.NowMicros - micros > 360_000_000 || target.Relay != relay)
                throw new InvalidDataException("Traverse returned an outdated or different relay.");
            status["state"] = "ok";
        }
        catch (Exception e) when (e is not OperationCanceledException || !cancel.IsCancellationRequested)
        {
            status["state"] = "failed";
            status["error"] = e.Message;
        }
        status["checked_unix"] = Now;
        checks[url] = status;
    }

    private static async Task<DialTarget?> TryLookupAsync(string url, string id, CancellationToken cancel)
    {
        try { return (await ResolveAsync(url, id, cancel).ConfigureAwait(false)).Target; }
        catch (Exception error) when (error is not OperationCanceledException || !cancel.IsCancellationRequested)
        {
            System.Diagnostics.Trace.TraceWarning("Could not resolve Tcode machine: {0}", error.Message);
            return null;
        }
    }

    internal async Task<IrohLink> ConnectAsync(IrohEndpoint endpoint, DialTarget target, string protocol, CancellationToken cancel,
        Func<string, CancellationToken, Task<string[]>>? browse = null)
    {
        if (!ValidId(target.Id)) throw new InvalidDataException("Invalid machine id.");
        var direct = target.Addresses.Where(ValidAddress).Distinct().Take(AddressLimit).ToArray();
        var relay = ValidUrl(target.Relay) ? target.Relay : null;
        if (relay != null || direct.Length != 0)
        {
            try
            {
                using var first = Timeout(cancel, 5);
                return await endpoint.ConnectAsync(new(target.Id, relay, direct), protocol, first.Token).ConfigureAwait(false);
            }
            catch (Exception e) when (e is IOException || e is OperationCanceledException && !cancel.IsCancellationRequested)
            {
                System.Diagnostics.Trace.TraceInformation("Retrying Tcode connection through discovery: {0}", e.Message);
            }
        }
        using var discovery = Timeout(cancel, 4);
        var lan = (browse ?? LocalDiscovery.BrowseAsync)(target.Id, discovery.Token);
        var lookups = Task.WhenAll(Lookups.Select(url => TryLookupAsync(url, target.Id, discovery.Token)));
        var hints = await lan.ConfigureAwait(false);
        try
        {
            var found = await lookups.ConfigureAwait(false);
            var published = found.OfType<DialTarget>().ToArray();
            relay = published.FirstOrDefault(t => t.Relay != null)?.Relay ?? relay;
            direct = hints.Concat(published.SelectMany(t => t.Addresses)).Concat(direct).Distinct().Take(AddressLimit).ToArray();
        }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested)
        {
            direct = hints.Concat(direct).Distinct().Take(AddressLimit).ToArray();
        }
        if (relay == null && direct.Length == 0) throw new IOException("no path to the machine");
        using var retry = Timeout(cancel, 12);
        try { return await endpoint.ConnectAsync(new(target.Id, relay, direct), protocol, retry.Token).ConfigureAwait(false); }
        catch (OperationCanceledException cause) when (!cancel.IsCancellationRequested)
        { throw new TimeoutException("The machine did not respond.", cause); }
    }
}
