#if !TCODE_BROWSER && !IOS && !ANDROID
using System.Diagnostics;
using System.Text;
using System.Text.Json.Nodes;

namespace Tcode;

internal sealed partial class Connection
{
    private Process? process;
    private Process? outbox;
    private readonly SemaphoreSlim outboxAccess = new(1, 1);

    private async Task<JsonNode?> OutboxAsync(JsonObject request, CancellationToken cancel)
    {
        await outboxAccess.WaitAsync(cancel).ConfigureAwait(false);
        try
        {
            if (Volatile.Read(ref disposed) != 0) throw new ObjectDisposedException(nameof(Connection));
            outbox ??= Launch("--outbox", machine);
            if (outbox.HasExited) throw new IOException("Outbox process exited.");
            await outbox.StandardInput.WriteLineAsync(request.ToJsonString()).ConfigureAwait(false);
            await outbox.StandardInput.FlushAsync().ConfigureAwait(false);
            var line = await outbox.StandardOutput.ReadLineAsync().ConfigureAwait(false);
            if (line == null) throw new IOException(await outbox.StandardError.ReadToEndAsync().ConfigureAwait(false));
            var result = JsonNode.Parse(line);
            if (result?["error"] is { } error) throw new IOException(error.ToString());
            return result;
        }
        finally { outboxAccess.Release(); }
    }

    private string? lastDiagnostic;
    private static Process Launch(params string[] args)
    {
        var name = OperatingSystem.IsWindows() ? "tcode-fuju-host.exe" : "tcode-fuju-host";
        var info = new ProcessStartInfo(System.IO.Path.Combine(AppContext.BaseDirectory, name))
        {
            CreateNoWindow = true,
            UseShellExecute = false,
            RedirectStandardInput = true,
            RedirectStandardError = true,
            RedirectStandardOutput = true,
            StandardInputEncoding = new UTF8Encoding(false),
            StandardOutputEncoding = Encoding.UTF8,
            StandardErrorEncoding = Encoding.UTF8
        };
        foreach (var arg in args) info.ArgumentList.Add(arg);
        return Process.Start(info) ?? throw new IOException($"Could not start {name}.");
    }

    internal Action<JsonNode>? StartupChanged { get; set; }

    private async Task OpenAsync(string? hostId, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
#if TCODE_VISUAL_PHONE
        const string localMode = "--phone-example";
#else
        const string localMode = "--gui";
#endif
        process = hostId == null ? Launch(localMode) : Launch("--connect", hostId);
        process.ErrorDataReceived += (_, e) =>
        {
            if (e.Data is { Length: > 0 } line) lastDiagnostic = line;
        };
        process.BeginErrorReadLine();
        if (hostId != null) return;
        var input = process.StandardInput;
        using var stop = cancel.Register(() =>
        {
            try { input.Close(); }
            catch (Exception error) when (error is IOException or InvalidOperationException) { }
        });
        try
        {
            while (await process.StandardOutput.ReadLineAsync(cancel).ConfigureAwait(false) is { } line)
            {
                var message = JsonNode.Parse(line);
                if ((string?)message?["type"] != "startup" || message?["content"] is not JsonObject state)
                    throw new IOException("Invalid Tcode startup response.");
                if ((string?)state["state"] == "ready")
                {
                    if ((bool?)state["continue"] == true)
                    {
                        await process.StandardInput.WriteLineAsync("continue".AsMemory(), cancel).ConfigureAwait(false);
                        await process.StandardInput.FlushAsync(cancel).ConfigureAwait(false);
                    }
                    StartupChanged?.Invoke(state);
                    return;
                }
                StartupChanged?.Invoke(state);
                if ((string?)state["state"] == "failed") throw new IOException((string?)state["reason"]);
                if ((string?)state["state"] == "cancelled") throw new OperationCanceledException(cancel);
            }
            await process.WaitForExitAsync(cancel).ConfigureAwait(false);
            throw new IOException(lastDiagnostic ?? "The Tcode host closed during startup.");
        }
        catch
        {
            // EOF requests a clean migration stop. Drain final progress and let the store
            // release its lock before a retry can open the same data directory.
            process.StandardInput.Close();
            await process.StandardOutput.ReadToEndAsync().ConfigureAwait(false);
            await process.WaitForExitAsync().ConfigureAwait(false);
            throw;
        }
    }

    private async Task<string?> ReadAsync(CancellationToken cancel)
    {
        var child = process ?? throw new InvalidOperationException("Connection is closed.");
        var line = await child.StandardOutput.ReadLineAsync(cancel).ConfigureAwait(false);
        if (line != null) return line;
        await child.WaitForExitAsync(cancel).ConfigureAwait(false);
        if (child.ExitCode != 0)
        {
            var error = lastDiagnostic ?? $"Host exited with code {child.ExitCode}.";
            if (error.Contains("AuthenticationRejected") || error.Contains("ProtocolMismatch") ||
                error.Contains("AccessClosed") || error.Contains("No paired machine with this id"))
                CanRetry = false;
            throw new IOException(error);
        }
        return null;
    }

    private async Task WriteAsync(string line, CancellationToken cancel)
    {
        var input = process?.StandardInput ?? throw new InvalidOperationException("Connection is closed.");
        await input.WriteLineAsync(line.AsMemory(), cancel).ConfigureAwait(false);
        await input.FlushAsync(cancel).ConfigureAwait(false);
    }

    private async Task CloseAsync()
    {
        await outboxAccess.WaitAsync().ConfigureAwait(false);
        try
        {
            if (outbox != null)
            {
                outbox.StandardInput.Close();
                await outbox.WaitForExitAsync().ConfigureAwait(false);
                outbox.Dispose();
                outbox = null;
            }
        }
        finally { outboxAccess.Release(); }
        var child = process;
        if (child == null) return;
        // A host can have more subscription output queued than fits in the pipe. Keep draining it
        // after the protocol reader stops so the host can finish writing and flush its project store.
        async Task Drain()
        {
            if (pump != null) await pump.ConfigureAwait(false);
            await child.StandardOutput.BaseStream.CopyToAsync(Stream.Null).ConfigureAwait(false);
        }
        var drain = Drain();
        try
        {
            await writer.WaitAsync().ConfigureAwait(false);
            try { child.StandardInput.Close(); }
            finally { writer.Release(); }
            await Task.WhenAll(drain, child.WaitForExitAsync()).ConfigureAwait(false);
        }
        finally
        {
            child.Dispose();
            process = null;
        }
    }

    private static async Task<string> OneShotAsync(string? input, params string[] args)
    {
        using var child = Launch(args);
        if (input != null) await child.StandardInput.WriteLineAsync(input).ConfigureAwait(false);
        child.StandardInput.Close();
        var output = child.StandardOutput.ReadToEndAsync();
        var errors = child.StandardError.ReadToEndAsync();
        await Task.WhenAll(output, errors, child.WaitForExitAsync()).ConfigureAwait(false);
        if (child.ExitCode != 0) throw new IOException((await errors).Trim());
        return await output.ConfigureAwait(false);
    }

    private static async Task<JsonNode?> StoreWhileOffline(string host, JsonObject request)
        => JsonNode.Parse(await OneShotAsync(request.ToJsonString(), "--outbox", host).ConfigureAwait(false));

    internal static async Task<string> PairAsync(string invitation, string? address = null)
        => (string?)(JsonNode.Parse(await OneShotAsync(invitation, address == null ? ["--pair"] : ["--pair", "--address", address]).ConfigureAwait(false))?["host_id"])
           ?? throw new InvalidDataException("Missing paired machine ID.");

    internal static Task ForgetAsync(string id) => OneShotAsync(null, "--forget", id);

    internal static async Task<JsonArray> ListHostsAsync() => JsonNode.Parse(await OneShotAsync(null, "--list-hosts").ConfigureAwait(false))?.AsArray() ?? throw new InvalidDataException("Missing machine list.");
}
#endif
