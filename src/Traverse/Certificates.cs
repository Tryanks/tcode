using System.Buffers;
using System.Buffers.Binary;
using System.IO.Pipelines;
using System.Net.Security;
using System.Net.Sockets;
using System.Security.Authentication;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
using System.Text;
using Microsoft.AspNetCore.Connections;
using Microsoft.AspNetCore.Server.Kestrel.Core;
using Microsoft.AspNetCore.Server.Kestrel.Https;

namespace Tcode.Traverse;

internal sealed class Certificates : IDisposable
{
    internal const string Production = "https://acme-v02.api.letsencrypt.org/directory";
    private sealed class Certificate(string path, string key) : IDisposable
    {
        private readonly X509Certificate2Collection chain = [];
        internal readonly X509Certificate2 Leaf = X509Certificate2.CreateFromPemFile(path, key);

        internal SslStreamCertificateContext Prepare()
        {
            chain.ImportFromPemFile(path);
            return SslStreamCertificateContext.Create(Leaf, chain, offline: true);
        }

        public void Dispose()
        {
            Leaf.Dispose();
            foreach (var cert in chain) cert.Dispose();
        }
    }

    private readonly Lock gate = new();
    private readonly string certificate;
    private readonly string privateKey;
    private readonly TimeSpan refresh;
    private readonly bool acme;
    private readonly ILogger logger;
    private DateTimeOffset next;
    private DateTime modified;
    private Certificate? active;
    private Certificate? previous;
    private SslStreamCertificateContext? current;

    internal static string CachePath(Config config)
    {
        var url = config.Tls.AcmeDirectory ?? Production;
        var hash = SHA256.HashData(Encoding.UTF8.GetBytes(config.Hostname + "\0" + url));
        var id = Convert.ToBase64String(hash).TrimEnd('=').Replace('+', '-').Replace('/', '_');
        return Path.Combine(config.DataDir, "acme", "cached_cert_" + id);
    }

    internal Certificates(Config config, ILogger logger)
    {
        this.logger = logger;
        acme = config.Tls.Mode == "letsencrypt";
        certificate = acme ? CachePath(config) : Path.GetFullPath(config.Tls.Cert);
        privateKey = acme ? certificate : Path.GetFullPath(config.Tls.Key);
        refresh = acme ? TimeSpan.FromSeconds(5) : TimeSpan.FromDays(1);
        if (!acme || File.Exists(certificate)) Load();
        if (config.Tls.Mode == "manual") next = DateTimeOffset.MaxValue;
    }

    private SslStreamCertificateContext Load()
    {
        lock (gate)
        {
            var now = DateTimeOffset.UtcNow;
            if (current != null && now < next) return current;
            var changed = File.GetLastWriteTimeUtc(certificate);
            next = now + refresh;
            if (current != null && modified == changed) return current;
            Certificate? incoming = null;
            try
            {
                incoming = new Certificate(certificate, privateKey);
                var context = incoming.Prepare();
                previous?.Dispose();
                previous = active;
                active = incoming;
                modified = changed;
                current = context;
                return context;
            }
            catch (Exception error) when (error is IOException or CryptographicException or UnauthorizedAccessException)
            {
                incoming?.Dispose();
                if (current == null) throw;
                next = now + TimeSpan.FromMinutes(1);
                logger.LogWarning(error, "TLS renewal could not be loaded. Retaining the existing certificate");
                return current;
            }
        }
    }

    internal bool Matches(X509Certificate? peer)
    {
        if (peer == null) return false;
        var raw = peer.GetRawCertData();
        lock (gate)
            return active != null && raw.AsSpan().SequenceEqual(active.Leaf.RawDataMemory.Span) ||
                previous != null && raw.AsSpan().SequenceEqual(previous.Leaf.RawDataMemory.Span);
    }

    internal static void Attach(ListenOptions listener, bool acme, Func<Certificates> certificates, Func<RelayWorker> service)
    {
        if (acme) listener.Use(next => async connection =>
        {
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(connection.ConnectionClosed);
            timeout.CancelAfter(TimeSpan.FromSeconds(30));
            if (!await IsAcmeAsync(connection.Transport.Input, timeout.Token))
            {
                await next(connection);
                return;
            }
            var worker = service();
            if (worker.Relay == null || worker.Stopped.IsCancellationRequested) return;
            using var client = new TcpClient();
            await client.ConnectAsync(worker.Relay, timeout.Token);
            await using var tunnel = client.GetStream();
            await RelayProxy.CopyAsync(connection.Transport.Input.AsStream(leaveOpen: true),
                connection.Transport.Output.AsStream(leaveOpen: true), tunnel, timeout.Token);
        });

        listener.UseHttps(new TlsHandshakeCallbackOptions
        {
            HandshakeTimeout = TimeSpan.FromSeconds(30),
            OnConnection = _ => ValueTask.FromResult(new SslServerAuthenticationOptions
            {
                ServerCertificateContext = certificates().Load(),
                EnabledSslProtocols = SslProtocols.Tls12 | SslProtocols.Tls13,
                ApplicationProtocols = [SslApplicationProtocol.Http11]
            })
        });
    }

    internal static async ValueTask<bool> IsAcmeAsync(PipeReader input, CancellationToken cancel)
    {
        int needed = 5;
        while (needed <= 32768)
        {
            var read = await input.ReadAtLeastAsync(needed, cancel);
            var buffer = read.Buffer;
            try
            {
                if (buffer.Length < needed || read.IsCanceled) return false;
                var data = buffer.Slice(0, needed).ToArray();
                if (data[0] != 22 || data[1] != 3) return false;
                if (needed == 5)
                {
                    needed += BinaryPrimitives.ReadUInt16BigEndian(data.AsSpan(3));
                    if (needed == 5) return false;
                    continue;
                }
                return AcmeHello(data.AsSpan(5));
            }
            finally { input.AdvanceTo(buffer.Start, buffer.Start); }
        }
        return false;
    }

    private static bool AcmeHello(ReadOnlySpan<byte> hello)
    {
        static bool Field(ref ReadOnlySpan<byte> source, int prefix, out ReadOnlySpan<byte> value)
        {
            value = default;
            if (source.Length < prefix) return false;
            int length = prefix == 1 ? source[0] : BinaryPrimitives.ReadUInt16BigEndian(source);
            if (source.Length < prefix + length) return false;
            value = source.Slice(prefix, length);
            source = source[(prefix + length)..];
            return true;
        }

        if (hello.Length < 38 || hello[0] != 1 || hello[1] != 0 ||
            BinaryPrimitives.ReadUInt16BigEndian(hello[2..]) != hello.Length - 4) return false;
        hello = hello[38..];
        if (!Field(ref hello, 1, out _) || !Field(ref hello, 2, out _) || !Field(ref hello, 1, out _) ||
            !Field(ref hello, 2, out var extensions) || !hello.IsEmpty) return false;
        bool acme = false;
        while (extensions.Length >= 4)
        {
            int kind = BinaryPrimitives.ReadUInt16BigEndian(extensions);
            extensions = extensions[2..];
            if (!Field(ref extensions, 2, out var content)) return false;
            if (kind != 16) continue;
            if (acme || !content.SequenceEqual("\0\v\nacme-tls/1"u8)) return false;
            acme = true;
        }
        return acme && extensions.IsEmpty;
    }

    public void Dispose()
    {
        active?.Dispose();
        previous?.Dispose();
    }
}
