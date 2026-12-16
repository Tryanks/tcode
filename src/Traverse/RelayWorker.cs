using System.Diagnostics;
using System.Net;
using System.Text;
using System.Text.Json.Nodes;
using Tcode.Remote;

namespace Tcode.Traverse;

internal sealed class RelayWorker(Config config, ILogger logger) : IAsyncDisposable
{
    private readonly TaskCompletionSource<IPEndPoint> http = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private readonly TaskCompletionSource<IPEndPoint> quic = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private readonly TaskCompletionSource<IPEndPoint> metrics = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private readonly CancellationTokenSource stopped = new();
    private Process? child;
    private Task? completed;
    private int closing;
    private string? failure;
    internal IPEndPoint? Relay { get; private set; }
    internal IPEndPoint? Metrics { get; private set; }
    internal IPEndPoint? Discovery { get; private set; }
    internal CancellationToken Stopped => stopped.Token;
    internal bool Failed => Volatile.Read(ref failure) != null;

    private static string Quote(string value) => JsonValue.Create(value)!.ToJsonString();

    internal string Configuration(Uri address)
    {
        var data = new StringBuilder()
            .AppendLine("enable_relay = true")
            .AppendLine("http_bind_addr = \"127.0.0.1:0\"")
            .AppendLine("metrics_bind_addr = \"127.0.0.1:0\"")
            .AppendLine(config.Metrics != null ? "enable_metrics = true" : "enable_metrics = false")
            .AppendLine(config.Quic ? "enable_quic_addr_discovery = true" : "enable_quic_addr_discovery = false")
            .AppendLine($"relay_urls = [{Quote(address.AbsoluteUri)}]");
        if (config.Relay.Rate != 0)
        {
            data.AppendLine("[limits.client.rx]").AppendLine($"bytes_per_second = {config.Relay.Rate}");
            if (config.Relay.Burst != 0) data.AppendLine($"max_burst_bytes = {config.Relay.Burst}");
        }
        if (!config.Tls.Enabled) return data.ToString();
        data.AppendLine("[tls]").AppendLine("https_bind_addr = \"127.0.0.1:0\"")
            .AppendLine($"quic_bind_addr = {Quote(config.Relay.Bind.ToString())}");
        if (config.Tls.Mode == "letsencrypt")
        {
            data.AppendLine("cert_mode = \"LetsEncrypt\"")
                .AppendLine("prod_tls = true")
                .AppendLine($"cert_dir = {Quote(Path.Combine(config.DataDir, "acme"))}")
                .AppendLine($"hostname = {Quote(config.Hostname!)}")
                .AppendLine($"contact = {Quote(config.Contact!)}");
        }
        else
        {
            data.AppendLine(config.Tls.Mode == "manual" ? "cert_mode = \"Manual\"" : "cert_mode = \"Reloading\"")
                .AppendLine($"manual_cert_path = {Quote(Path.GetFullPath(config.Tls.Cert))}")
                .AppendLine($"manual_key_path = {Quote(Path.GetFullPath(config.Tls.Key))}");
        }
        return data.ToString();
    }

    internal async Task StartAsync(Uri address, CancellationToken cancel)
    {
        var path = Path.Combine(config.DataDir, $"relay-{Guid.NewGuid():N}.toml");
        var exe = Path.Combine(AppContext.BaseDirectory, OperatingSystem.IsWindows() ? "iroh-relay.exe" : "iroh-relay");
        var start = new ProcessStartInfo(exe)
        {
            WorkingDirectory = config.DataDir, UseShellExecute = false, CreateNoWindow = true,
            RedirectStandardOutput = true, RedirectStandardError = true
        };
        start.ArgumentList.Add("--config-path");
        start.ArgumentList.Add(path);
        start.Environment["RUST_LOG"] = "info";
        start.Environment["NO_COLOR"] = "1";
        if (config.Tls.Mode == "letsencrypt")
            start.Environment["IROH_RELAY_ACME_URL"] = config.Tls.AcmeDirectory ?? Certificates.Production;
        try
        {
            await using (var file = new FileStream(path, RemoteDirectory.PrivateOptions(FileMode.CreateNew)))
                await file.WriteAsync(Encoding.UTF8.GetBytes(Configuration(address)), cancel);
            child = Process.Start(start) ?? throw new IOException("Could not start the bundled iroh relay.");
            completed = WatchAsync(child);
            using var ready = CancellationTokenSource.CreateLinkedTokenSource(cancel, stopped.Token);
            ready.CancelAfter(TimeSpan.FromSeconds(30));
            Relay = await http.Task.WaitAsync(ready.Token);
            if (config.Metrics != null) Metrics = await metrics.Task.WaitAsync(ready.Token);
            if (config.Quic) Discovery = await quic.Task.WaitAsync(ready.Token);
        }
        catch (OperationCanceledException error) when (!cancel.IsCancellationRequested)
        {
            throw new IOException(failure ?? "The bundled iroh relay did not become ready within 30 seconds.", error);
        }
        finally { File.Delete(path); }
    }

    private async Task ReadAsync(StreamReader reader)
    {
        while (await reader.ReadLineAsync() is { } line)
        {
            if (line.Contains(" WARN ", StringComparison.Ordinal) || line.Contains(" ERROR ", StringComparison.Ordinal) ||
                line.StartsWith("Error", StringComparison.Ordinal))
                logger.LogWarning("iroh relay {Message}", line);
            var value = line.AsSpan(line.LastIndexOf(' ') + 1);
            if (value.StartsWith("bind_addr=")) value = value["bind_addr=".Length..];
            if (!IPEndPoint.TryParse(value, out var endpoint) || endpoint.Port == 0) continue;
            if (line.Contains("QUIC server listening on", StringComparison.Ordinal))
            {
                if (endpoint.Address.Equals(config.Relay.Bind.Address)) quic.TrySetResult(endpoint);
                continue;
            }
            if (!endpoint.Address.Equals(IPAddress.Loopback)) continue;
            if (line.Contains("Starting metrics server on", StringComparison.Ordinal)) metrics.TrySetResult(endpoint);
            if (line.Contains(config.Tls.Enabled ? "[HTTPS/WSS] relay: serving on" : "[HTTP/WS] relay: serving on",
                StringComparison.Ordinal)) http.TrySetResult(endpoint);
        }
    }

    private async Task WatchAsync(Process process)
    {
        try
        {
            await Task.WhenAll(process.WaitForExitAsync(), ReadAsync(process.StandardOutput), ReadAsync(process.StandardError));
            if (Volatile.Read(ref closing) == 0 && process.ExitCode != 0)
            {
                failure = $"The iroh relay exited with code {process.ExitCode}.";
                logger.LogError("{Message}", failure);
            }
        }
        catch (Exception error)
        {
            failure = error.Message;
            logger.LogError(error, "Unable to supervise the iroh relay");
        }
        finally { await stopped.CancelAsync(); }
    }

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref closing, 1) != 0) return;
        try
        {
            if (child != null)
            {
                try { if (!child.HasExited) child.Kill(); }
                catch (InvalidOperationException) when (child.HasExited) { }
                if (completed != null) await completed;
            }
        }
        finally
        {
            child?.Dispose();
            stopped.Dispose();
        }
    }
}
