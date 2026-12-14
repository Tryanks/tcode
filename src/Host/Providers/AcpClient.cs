using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed class AcpClient(string cwd, CancellationToken stopping, Action<string, string?, string> written) : IAsyncDisposable
{
    private static readonly UTF8Encoding Utf8 = new(false, true);
    private readonly Dictionary<string, Terminal> terminals = [];
    private long sequence;
    private bool closed;

    internal static bool Supports(string method)
        => method is "fs/read_text_file" or "fs/write_text_file" or "terminal/create" or "terminal/output"
            or "terminal/wait_for_exit" or "terminal/kill" or "terminal/release";

    internal JsonObject? Output(string id) => terminals.GetValueOrDefault(id)?.Snapshot();

    internal async Task<JsonObject> HandleAsync(string method, JsonObject args, CancellationToken cancel)
    {
        ObjectDisposedException.ThrowIf(closed, this);
        switch (method)
        {
            case "fs/read_text_file":
                var content = Utf8.GetString(await File.ReadAllBytesAsync(Path.GetFullPath(args.Required("path"), cwd), cancel));
                if (args.Number("line") is not null || args.Number("limit") is not null)
                {
                    var start = (int)Math.Clamp(args.Number("line") ?? 1, 1, int.MaxValue) - 1;
                    var count = (int)Math.Clamp(args.Number("limit") ?? int.MaxValue, 0, int.MaxValue);
                    var lines = content.Replace("\r\n", "\n", StringComparison.Ordinal).Split('\n');
                    var end = lines.Length > 0 && lines[^1].Length == 0 ? lines.Length - 1 : lines.Length;
                    content = string.Join('\n', lines.Take(end).Skip(start).Take(count));
                }
                return new JsonObject { ["content"] = content };
            case "fs/write_text_file":
                var file = Path.GetFullPath(args.Required("path"), cwd);
                var text = args.Text("content") ?? throw new ArgumentException("Missing text content.");
                Directory.CreateDirectory(Path.GetDirectoryName(file)!);
                string? before = null;
                bool tracked = true;
                try { before = Utf8.GetString(await File.ReadAllBytesAsync(file, cancel)); }
                catch (FileNotFoundException) { }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException or DecoderFallbackException)
                {
                    tracked = false;
                    Console.Error.WriteLine($"No ACP recovery record for {file}. {e.Message}");
                }
                await File.WriteAllTextAsync(file, text, Utf8, cancel);
                if (tracked) written(file, before, text);
                return new();
            case "terminal/create":
                var directory = args.Trimmed("cwd") is { } path ? Path.GetFullPath(path, cwd) : cwd;
                var env = new Dictionary<string, string>();
                foreach (var row in args.Rows("env")) env[row.Required("name")] = row.Text("value") ?? "";
                var command = new HarnessCommand(args.Required("command"), args.Strings("args").ToArray(), env, directory, []);
                var limit = (int)Math.Clamp(args.Number("outputByteLimit") ?? 1024 * 1024, 0, 32 * 1024 * 1024);
                var child = await HarnessProcess.StartAsync(command, stopping, false);
                if (closed || cancel.IsCancellationRequested)
                {
                    await child.DisposeAsync();
                    throw new OperationCanceledException(cancel);
                }
                var id = $"term-{++sequence}";
                terminals.Add(id, new Terminal(child, limit, stopping));
                return new JsonObject { ["terminalId"] = id };
        }
        var key = args.Required("terminalId");
        if (method == "terminal/release")
        {
            if (terminals.Remove(key, out var existing)) await existing.DisposeAsync();
            return new();
        }
        if (!terminals.TryGetValue(key, out var terminal)) throw new ArgumentException($"Unknown terminal {key}.");
        switch (method)
        {
            case "terminal/output": return terminal.Snapshot();
            case "terminal/wait_for_exit": return (await terminal.Exit.WaitAsync(cancel)).Copy();
            case "terminal/kill": terminal.Kill(); return new();
            default: throw new NotSupportedException($"Unsupported client request {method}.");
        }
    }

    internal void Stop()
    {
        foreach (var child in terminals.Values) child.Kill();
    }

    public async ValueTask DisposeAsync()
    {
        closed = true;
        Stop();
        foreach (var child in terminals.Values.ToArray()) await child.DisposeAsync();
        terminals.Clear();
    }

    private sealed class Terminal : IAsyncDisposable
    {
        private readonly HarnessProcess process;
        private readonly int limit;
        private readonly object gate = new();
        private readonly Queue<byte[]> pieces = [];
        private int size;
        private int first;
        private bool truncated;
        internal Task<JsonObject> Exit { get; }

        internal Terminal(HarnessProcess process, int limit, CancellationToken stopping)
        {
            this.process = process;
            this.limit = limit;
            process.EndInput();
            Exit = FinishAsync(stopping);
        }

        private async Task<JsonObject> FinishAsync(CancellationToken stopping)
        {
            var stdout = CollectAsync(process.Output.BaseStream, stopping);
            var stderr = CollectAsync(process.Errors.BaseStream, stopping);
            var code = await process.ExitCodeAsync(stopping);
            await Task.WhenAll(stdout, stderr);
            return new JsonObject { ["exitCode"] = code };
        }

        private async Task CollectAsync(Stream reader, CancellationToken stopping)
        {
            byte[] buffer = new byte[8192];
            while (await reader.ReadAsync(buffer, stopping) is var count && count > 0)
            {
                lock (gate)
                {
                    pieces.Enqueue(buffer[..count]);
                    size += count;
                    while (size > limit && pieces.TryPeek(out var oldest))
                    {
                        truncated = true;
                        int skip = Math.Min(size - limit, oldest.Length - first);
                        first += skip;
                        size -= skip;
                        if (first != oldest.Length) break;
                        pieces.Dequeue();
                        first = 0;
                    }
                }
            }
        }

        internal JsonObject Snapshot()
        {
            lock (gate)
            {
                byte[] output = new byte[size];
                int offset = 0, skip = first;
                foreach (var piece in pieces)
                {
                    piece.AsSpan(skip).CopyTo(output.AsSpan(offset));
                    offset += piece.Length - skip;
                    skip = 0;
                }
                while (skip < output.Length && (output[skip] & 0xc0) == 0x80) skip++;
                return new JsonObject
                {
                    ["output"] = Encoding.UTF8.GetString(output, skip, output.Length - skip),
                    ["truncated"] = truncated, ["exitStatus"] = Exit.IsCompletedSuccessfully ? Exit.Result.Copy() : null
                };
            }
        }

        internal void Kill() => process.Stop();

        public async ValueTask DisposeAsync()
        {
            Kill();
            try { await Exit.WaitAsync(TimeSpan.FromSeconds(3)); }
            catch (Exception e) when (e is OperationCanceledException or IOException or TimeoutException) { }
            finally { await process.DisposeAsync(); }
        }
    }
}
