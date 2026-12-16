using System.Text;
using Tcode.Remote;

namespace Tcode.Traverse;

internal sealed class PacketService : IDisposable
{
    private readonly RateLimiter reads;
    private readonly RateLimiter writes;
    private readonly bool trust;
    private readonly PacketStore store;
    private readonly TimeSpan eviction;
    private long puts, rejected, limitedWrites, gets, missing, limitedReads, removed;

    private static long Now => DateTimeOffset.UtcNow.ToUnixTimeSeconds();
    private long Cutoff => Now - (long)eviction.TotalSeconds;

    internal PacketService(Config config)
    {
        reads = new(config.Store.Get);
        writes = new(config.Store.Put);
        trust = config.TrustForwarded;
        eviction = config.Store.Eviction;
        store = new PacketStore(config.DataDir, Cutoff);
        removed = store.Evict(Cutoff);
    }

    internal async Task EvictAsync(ILogger log, CancellationToken cancel)
    {
        using var tick = new PeriodicTimer(TimeSpan.FromSeconds(Math.Min(3600, eviction.TotalSeconds)));
        try
        {
            while (await tick.WaitForNextTickAsync(cancel))
            {
                try { Interlocked.Add(ref removed, store.Evict(Cutoff)); }
                catch (Microsoft.Data.Sqlite.SqliteException error) { log.LogError(error, "Could not evict expired pkarr records"); }
            }
        }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
    }

    internal string Metrics()
    {
        var text = new StringBuilder();
        void Counter(string name, ref long field)
        {
            text.Append("# TYPE pkarr_").Append(name).AppendLine(" counter")
                .Append("pkarr_").Append(name).Append("_total ").Append(Interlocked.Read(ref field)).AppendLine();
        }
        Counter("puts", ref puts);
        Counter("put_rejected", ref rejected);
        Counter("put_rate_limited", ref limitedWrites);
        Counter("gets", ref gets);
        Counter("get_missing", ref missing);
        Counter("get_rate_limited", ref limitedReads);
        Counter("evicted", ref removed);
        return text.ToString();
    }

    internal async Task HandleAsync(HttpContext context, string key)
    {
        var response = context.Response;
        var request = context.Request;
        var cancel = context.RequestAborted;
        response.Headers.AccessControlAllowOrigin = "*";
        response.Headers.AccessControlAllowMethods = "GET, PUT, OPTIONS";
        response.Headers.AccessControlAllowHeaders = "*";
        if (request.Method == "OPTIONS") { response.StatusCode = 204; return; }
        bool put = request.Method == "PUT";
        if (!put && request.Method is not ("GET" or "HEAD")) { response.StatusCode = 405; return; }
        if (!(put ? writes : reads).Allow(ClientAddress.For(context, trust)))
        {
            if (put) Interlocked.Increment(ref limitedWrites);
            else Interlocked.Increment(ref limitedReads);
            response.Headers.RetryAfter = "1";
            response.StatusCode = 429;
            return;
        }
        string id;
        try { id = Pkarr.Id(key); }
        catch (Exception error) when (error is IOException or InvalidDataException)
        {
            if (put) Interlocked.Increment(ref rejected);
            response.StatusCode = 400;
            return;
        }
        if (!put)
        {
            if (store.Get(id) is not { } bytes)
            {
                Interlocked.Increment(ref missing);
                response.StatusCode = 404;
                return;
            }
            Interlocked.Increment(ref gets);
            response.Headers.CacheControl = "public, max-age=300";
            response.ContentType = "application/octet-stream";
            response.ContentLength = bytes.Length;
            if (request.Method != "HEAD") await response.Body.WriteAsync(bytes, cancel);
            return;
        }

        var buffer = new byte[Pkarr.MaxPayload + 1];
        int length = request.ContentLength > Pkarr.MaxPayload ? buffer.Length :
            await request.Body.ReadAtLeastAsync(buffer, buffer.Length, throwOnEndOfStream: false, cancel);
        if (length > Pkarr.MaxPayload)
        {
            Interlocked.Increment(ref rejected);
            response.StatusCode = 413;
            return;
        }
        var payload = buffer[..length];
        try { Pkarr.Read(id, payload); }
        catch (Exception error) when (error is IOException or InvalidDataException)
        {
            Interlocked.Increment(ref rejected);
            response.StatusCode = 400;
            return;
        }
        if (store.Put(id, payload, Now))
        {
            Interlocked.Increment(ref puts);
            response.StatusCode = 204;
            return;
        }
        Interlocked.Increment(ref rejected);
        response.StatusCode = 409;
        await response.WriteAsync("a newer packet is stored", cancel);
    }

    public void Dispose() => store.Dispose();
}
