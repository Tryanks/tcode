using System.Diagnostics;
using System.Globalization;
using System.Net;

namespace Tcode.Traverse;

internal static class ClientAddress
{
    internal static IPAddress? Forwarded(HttpRequest request)
    {
        var address = request.Headers["X-Forwarded-For"].FirstOrDefault()?.Split(',', 2)[0].Trim();
        return IPAddress.TryParse(address, out var parsed) ? parsed : null;
    }

    internal static IPAddress For(HttpContext context, bool trust)
    {
        var ip = (trust ? Forwarded(context.Request) : null) ?? context.Connection.RemoteIpAddress ?? IPAddress.None;
        return ip.IsIPv4MappedToIPv6 ? ip.MapToIPv4() : ip;
    }
}

internal sealed class RegionGate(RegionSettings options)
{
    private long far;

    private bool Nearby(HttpRequest request)
    {
        if (!options.TrustHeaders) return false;
        if (ulong.TryParse(request.Headers["X-TCP-RTT"].FirstOrDefault()?.Trim(), NumberStyles.None,
            CultureInfo.InvariantCulture, out var micros) && micros <= 1000UL * options.HomeMilliseconds)
            return true;
        if (ClientAddress.Forwarded(request) is not { } forwarded) return false;
        return options.Allowed.Any(range => range.Contains(forwarded));
    }

    internal async Task AdmitAsync(HttpContext context, RequestDelegate relay)
    {
        if (!options.Enabled || Nearby(context.Request))
        {
            await relay(context);
            return;
        }
        var used = Interlocked.Increment(ref far);
        try
        {
            if (used <= options.FarQuota) await relay(context);
            else
            {
                context.Response.StatusCode = StatusCodes.Status403Forbidden;
                await context.Response.WriteAsync("The region quota is in use.", context.RequestAborted);
            }
        }
        finally { Interlocked.Decrement(ref far); }
    }
}

internal sealed class RateLimiter(Bucket options)
{
    private readonly Lock gate = new();
    private readonly Dictionary<IPAddress, (double Tokens, long Checked)> entries = [];
    private long sweep;

    private double Tokens((double Tokens, long Checked) bucket, long now)
        => Math.Min(options.Burst, bucket.Tokens + options.Rate * Stopwatch.GetElapsedTime(bucket.Checked, now).TotalSeconds);

    internal bool Allow(IPAddress ip)
    {
        lock (gate)
        {
            long now = Stopwatch.GetTimestamp();
            if (entries.Count > 4096 && now >= sweep)
            {
                foreach (var (id, value) in entries)
                    if (Tokens(value, now) >= options.Burst) entries.Remove(id);
                sweep = now + Stopwatch.Frequency;
            }
            double available;
            if (entries.TryGetValue(ip, out var current)) available = Tokens(current, now);
            else
            {
                if (entries.Count >= 131072) return false;
                available = options.Burst;
            }
            bool allowed = available >= 1;
            entries[ip] = (allowed ? available - 1 : available, now);
            return allowed;
        }
    }
}
