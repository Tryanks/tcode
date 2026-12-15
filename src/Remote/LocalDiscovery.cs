using System.Net;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Text;
using Makaretu.Dns;

namespace Tcode.Remote;

internal sealed class LocalDiscovery : IDisposable
{
    private const string Service = "_tcode._udp";
    private readonly MulticastService mdns = new(interfaces => interfaces.Where(i => i.NetworkInterfaceType != NetworkInterfaceType.Loopback));
    private readonly ServiceDiscovery browser;
    private ServiceProfile? advertisement;

    private LocalDiscovery()
    {
        browser = new ServiceDiscovery(mdns);
        try { mdns.Start(); }
        catch { Dispose(); throw; }
    }

    internal static bool Usable(IPAddress ip)
    {
        if (IPAddress.IsLoopback(ip) || ip.Equals(IPAddress.Any) || ip.Equals(IPAddress.IPv6Any)
            || ip.Equals(IPAddress.Broadcast) || ip.IsIPv6LinkLocal || ip.IsIPv6Multicast) return false;
        if (ip.AddressFamily == AddressFamily.InterNetworkV6) return true;
        var bytes = ip.GetAddressBytes();
        return bytes[0] < 224 && (bytes[0] != 169 || bytes[1] != 254);
    }

    internal static LocalDiscovery Publish(string id, string name, ushort port, IEnumerable<IPAddress> addresses)
    {
        var lan = new LocalDiscovery();
        try
        {
            var profile = new ServiceProfile(id[..32], Service, port, addresses.Where(Usable).Distinct().ToArray());
            var display = new StringBuilder();
            var count = 0;
            foreach (var rune in name.Trim().EnumerateRunes())
            {
                if (Rune.IsControl(rune)) continue;
                count += rune.Utf8SequenceLength;
                if (count > 64) break;
                display.Append(rune);
            }
            profile.AddProperty("v", "1");
            profile.AddProperty("id", id);
            profile.AddProperty("name", display.ToString());
            lan.advertisement = profile;
            lan.browser.Advertise(profile);
            lan.browser.Announce(profile, 1);
            return lan;
        }
        catch { lan.Dispose(); throw; }
    }

    internal static async Task<string[]> BrowseAsync(string hostId, CancellationToken cancel)
    {
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        timeout.CancelAfter(TimeSpan.FromMilliseconds(2500));
        try
        {
            using var lan = new LocalDiscovery();
            var found = new TaskCompletionSource<string[]>(TaskCreationOptions.RunContinuationsAsynchronously);
            lan.mdns.AnswerReceived += (_, packet) =>
            {
                var records = packet.Message.Answers.Concat(packet.Message.AdditionalRecords).ToList();
                foreach (var text in records.OfType<TXTRecord>())
                {
                    if (!text.Name.ToString().TrimEnd('.').EndsWith("." + Service + ".local", StringComparison.OrdinalIgnoreCase) ||
                        !text.Strings.Contains("v=1") || !text.Strings.Contains("id=" + hostId)) continue;
                    var service = records.OfType<SRVRecord>().FirstOrDefault(s => s.Name == text.Name);
                    if (service == null || service.Port == 0) continue;
                    var addresses = records.OfType<Makaretu.Dns.AddressRecord>()
                        .Where(a => a.Name == service.Target && Usable(a.Address))
                        .Select(a => new IPEndPoint(a.Address, service.Port).ToString())
                        .Distinct().Take(RemoteProtocol.AddressLimit).ToArray();
                    if (addresses.Length > 0) found.TrySetResult(addresses);
                }
            };
            lan.browser.QueryServiceInstances(Service);
            try { return await found.Task.WaitAsync(TimeSpan.FromMilliseconds(1100), timeout.Token).ConfigureAwait(false); }
            catch (TimeoutException)
            {
                timeout.Token.ThrowIfCancellationRequested();
                lan.browser.QueryServiceInstances(Service);
                return await found.Task.WaitAsync(timeout.Token).ConfigureAwait(false);
            }
        }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested) { return []; }
        catch (Exception e) when (e is SocketException or NetworkInformationException or IOException or PlatformNotSupportedException)
        {
            System.Diagnostics.Trace.TraceWarning("Tcode LAN discovery unavailable: {0}", e.Message);
            return [];
        }
    }

    public void Dispose()
    {
        try { if (advertisement != null) browser.Unadvertise(advertisement); }
        finally { browser.Dispose(); mdns.Dispose(); }
    }
}
