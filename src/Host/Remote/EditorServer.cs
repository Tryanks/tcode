using System.Collections.Concurrent;
using System.Diagnostics;
using System.Security.Claims;
using System.Text;
using System.Text.Json.Nodes;
using JustSFTP.Protocol.Models;
using JustSFTP.Server;
using Microsoft.DevTunnels.Ssh;
using Microsoft.DevTunnels.Ssh.Events;
using Microsoft.DevTunnels.Ssh.IO;
using Microsoft.DevTunnels.Ssh.Messages;
using MiniPty;
using Tcode.Remote;

namespace Tcode.Host;

internal sealed class EditorServer(string dataDirectory) : IAsyncDisposable
{
    private readonly SemaphoreSlim keyLock = new(1);
    private EditorHostKey? key;

    internal async Task ServeAsync(BufferedStream input, IrohStream output, CancellationToken cancel)
    {
        await keyLock.WaitAsync(cancel);
        try { key ??= await EditorHostKey.LoadAsync(dataDirectory, cancel); }
        finally { keyLock.Release(); }
        var config = new SshSessionConfiguration();
        config.PublicKeyAlgorithms.Clear();
        config.PublicKeyAlgorithms.Add(new EditorHostKey.Ed25519());
        config.AuthenticationMethods.Clear();
        config.AuthenticationMethods.Add("none");
        var sessions = new ConcurrentDictionary<uint, EditorChannel>();
        using var session = new EditorSession(config, sessions)
        {
            Credentials = new SshServerCredentials(key),
            ConnectTimeout = TimeSpan.FromSeconds(15)
        };
        var completed = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        using var lifetime = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        session.Authenticating += (_, request) =>
        {
            if (request.AuthenticationType == SshAuthenticationType.ClientNone && !lifetime.IsCancellationRequested)
                request.AuthenticationTask = Task.FromResult<ClaimsPrincipal?>(
                    new ClaimsPrincipal(new ClaimsIdentity("iroh")));
        };
        session.ChannelOpening += (_, request) =>
        {
            var channel = request.Channel;
            if (channel.ChannelType != "session" || sessions.Count >= 32 || session.Principal?.Identity?.IsAuthenticated != true)
            {
                request.FailureReason = (SshChannelOpenFailureReason)1;
                return;
            }
            var opened = new EditorChannel(channel, lifetime.Token);
            sessions[channel.ChannelId] = opened;
            channel.Closed += (_, _) =>
            {
                opened.Stop();
                sessions.TryRemove(channel.ChannelId, out var _);
            };
        };
        session.Closed += (_, _) => completed.TrySetResult();
        await RemoteProtocol.WriteAsync(output, new JsonObject { ["type"] = "connected" }, cancel);
        using var stream = new RemoteDuplex(input, output);
        try
        {
            await session.ConnectAsync(stream, cancel);
            await completed.Task.WaitAsync(cancel);
        }
        finally
        {
            lifetime.Cancel();
            session.Dispose();
            await Task.WhenAll(sessions.Values.Select(channel => channel.Done));
        }
    }

    public ValueTask DisposeAsync()
    {
        key?.Dispose();
        keyLock.Dispose();
        return ValueTask.CompletedTask;
    }

    private sealed class EditorSession(SshSessionConfiguration config, ConcurrentDictionary<uint, EditorChannel> channels)
        : SshServerSession(config, new TraceSource("Tcode.Editor"))
    {
        protected override Task HandleMessageAsync(SshMessage message, CancellationToken cancellation)
        {
            if (message is ChannelWindowAdjustMessage adjust && channels.TryGetValue(adjust.RecipientChannel, out var channel)
                && channel.AdjustWindow(adjust.BytesToAdd)) return Task.CompletedTask;
            return base.HandleMessageAsync(message, cancellation);
        }
    }

    private sealed class Request : ChannelRequestMessage
    {
        internal string? Text, Value;
        internal PtySize? Size;

        protected override void OnRead(ref SshDataReader reader)
        {
            base.OnRead(ref reader);
            switch (RequestType)
            {
                case "env":
                    Text = reader.ReadString(Encoding.UTF8);
                    Value = reader.ReadString(Encoding.UTF8);
                    break;
                case "exec":
                case "subsystem":
                    Text = reader.ReadString(Encoding.UTF8);
                    break;
                case "pty-req":
                    Text = reader.ReadString(Encoding.UTF8);
                    goto case "window-change";
                case "window-change":
                    Size = new PtySize((int)Math.Clamp(reader.ReadUInt32(), 1, ushort.MaxValue),
                        (int)Math.Clamp(reader.ReadUInt32(), 1, ushort.MaxValue));
                    break;
            }
        }
    }

    private sealed class EditorChannel
    {
        private readonly SshChannel channel;
        private readonly SshStream stream;
        private readonly EditorOutput output;
        private bool pipes;
        private readonly CancellationTokenSource lifetime;
        private readonly Dictionary<string, string?> environment = new(StringComparer.Ordinal);
        private PtySize? size;
        private PtySession? terminal;
        private bool started;
        internal Task Done { get; private set; } = Task.CompletedTask;
        private static string Home => Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);

        internal EditorChannel(SshChannel channel, CancellationToken cancel)
        {
            this.channel = channel;
            lifetime = CancellationTokenSource.CreateLinkedTokenSource(cancel);
            stream = new SshStream(channel);
            output = new EditorOutput(channel);
            channel.Request += Requested;
        }

        internal bool AdjustWindow(uint bytes)
        {
            if (!started || pipes) output.Grant(bytes);
            return pipes;
        }

        internal void Stop()
        {
            channel.Request -= Requested;
            lifetime.Cancel();
            if (!started) { output.Dispose(); stream.Dispose(); lifetime.Dispose(); }
        }

        private void Requested(object? sender, SshRequestEventArgs<ChannelRequestMessage> args)
        {
            if (lifetime.IsCancellationRequested) return;
            var request = args.Request.ConvertTo<Request>();
            switch (args.RequestType)
            {
                case "env" when !started && request.Text is { } name && request.Value is { } value:
                    if (name is not ("TERM" or "LANG" or "COLORTERM" or "TERM_PROGRAM") &&
                        !name.StartsWith("LC_", StringComparison.Ordinal)) return;
                    if (name.Length > 64 || value.Length > 4096 || environment.Count >= 32 || value.Contains('\0')) return;
                    environment[name] = value;
                    break;
                case "pty-req" when !started:
                    environment["TERM"] = request.Text;
                    size = request.Size;
                    break;
                case "window-change" when size != null && request.Size.HasValue:
                    size = request.Size;
                    if (terminal is { HasExited: false } pty) pty.Resize(size.Value);
                    break;
                case "shell" when !started:
                case "exec" when !started && request.Text != null:
                case "subsystem" when !started && request.Text == "sftp":
                    pipes = size == null && args.RequestType != "subsystem";
                    started = true;
                    Done = Task.Run(() => RunAsync(args.RequestType, request.Text));
                    break;
                default: return;
            }
            args.IsAuthorized = true;
        }

        private async Task RunAsync(string type, string? text)
        {
            var cancel = lifetime.Token;
            int code = 0;
            try
            {
                if (type == "subsystem")
                {
                    using var filesystem = new EditorFiles(Home);
                    using var server = new SFTPServer(stream, stream, filesystem, maxMessageLength: 1024 * 1024);
                    await server.Run(cancel);
                }
                else
                {
                    var windows = OperatingSystem.IsWindows();
                    var shell = Environment.GetEnvironmentVariable(windows ? "COMSPEC" : "SHELL");
                    if (string.IsNullOrWhiteSpace(shell)) shell = windows ? "cmd.exe" : "/bin/sh";
                    var cmd = windows && Path.GetFileNameWithoutExtension(shell).Equals("cmd", StringComparison.OrdinalIgnoreCase);
                    string[] args = text == null ? windows ? [] : ["-l"] : cmd ? ["/s", "/c", text] : ["-c", text];
                    code = size == null ? await PipesAsync(shell, args, cancel) : await TerminalAsync(shell, args, cancel);
                }
            }
            catch (Exception error) when (error is not OperationCanceledException)
            {
                Trace.TraceWarning("Editor channel stopped: {0}", error.Message);
                code = 127;
            }
            catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
            finally
            {
                try
                {
                    if (!channel.IsClosed && !cancel.IsCancellationRequested) await channel.CloseAsync(unchecked((uint)code), cancel);
                }
                catch (Exception error) when (error is OperationCanceledException or IOException or ObjectDisposedException) { }
                output.Dispose();
                stream.Dispose();
                lifetime.Dispose();
            }
        }

        private async Task<int> PipesAsync(string shell, string[] args, CancellationToken cancel)
        {
            var start = new ProcessStartInfo(shell)
            {
                WorkingDirectory = Home, UseShellExecute = false, CreateNoWindow = true,
                RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true
            };
            if (OperatingSystem.IsWindows() && args is ["/s", "/c", var command])
                start.Arguments = $"/d /s /c \"{command}\"";
            else
                foreach (var arg in args) start.ArgumentList.Add(arg);
            foreach (var (key, value) in environment) start.Environment[key] = value;
            using var child = Process.Start(start) ?? throw new IOException("Could not start the editor session.");
            using var stdin = CancellationTokenSource.CreateLinkedTokenSource(cancel);
            async Task ReadInputAsync()
            {
                try { await stream.CopyToAsync(child.StandardInput.BaseStream, stdin.Token); }
                catch (Exception e) when (e is IOException or OperationCanceledException or ObjectDisposedException) { }
                finally { child.StandardInput.Close(); }
            }
            var copy = ReadInputAsync();
            try
            {
                await Task.WhenAll(output.CopyAsync(child.StandardOutput.BaseStream, false, cancel),
                    output.CopyAsync(child.StandardError.BaseStream, true, cancel), child.WaitForExitAsync(cancel));
                return child.ExitCode;
            }
            finally
            {
                stdin.Cancel();
                if (!child.HasExited) child.Kill(entireProcessTree: true);
                await copy;
            }
        }

        private async Task<int> TerminalAsync(string shell, string[] args, CancellationToken cancel)
        {
            await using var process = Pty.Start(new PtyStartInfo
            {
                FileName = shell, Arguments = args, WorkingDirectory = Home, KillProcessTree = true,
                Size = size!.Value, Environment = environment, TerminalName = environment.GetValueOrDefault("TERM") ?? "xterm-256color"
            });
            terminal = process;
            using var stdin = CancellationTokenSource.CreateLinkedTokenSource(cancel);
            async Task ReadInputAsync()
            {
                try
                {
                    var buffer = new byte[16384];
                    int count;
                    while ((count = await stream.ReadAsync(buffer, stdin.Token)) != 0)
                        await process.WriteInputAsync(buffer.AsMemory(0, count), stdin.Token);
                }
                catch (Exception e) when (e is IOException or OperationCanceledException or ObjectDisposedException) { }
            }
            var copy = ReadInputAsync();
            try
            {
                await foreach (var chunk in process.ReadOutputAsync(cancel)) await stream.WriteAsync(chunk.Data, cancel);
                return (await process.WaitForExitAsync(cancel)).ExitCode;
            }
            finally
            {
                terminal = null;
                stdin.Cancel();
                if (!process.HasExited) process.Kill();
                await copy;
            }
        }
    }

    private sealed class EditorFiles(string home) : DefaultSFTPHandler(new SFTPPath(home))
    {
        public override string GetPhysicalPath(SFTPPath path)
        {
            var name = path.Path;
            if (OperatingSystem.IsWindows() && name.Length >= 3 && name[0] == '/' && char.IsAsciiLetter(name[1]) && name[2] == ':')
                name = name[1..];
            return Path.GetFullPath(string.IsNullOrEmpty(name) ? "." : name, home);
        }

        public override Task<SFTPPath> RealPath(SFTPPath path, CancellationToken cancellationToken = default)
        {
            var resolved = GetPhysicalPath(path);
            return Task.FromResult(new SFTPPath(OperatingSystem.IsWindows() ? "/" + resolved.Replace('\\', '/') : resolved));
        }
    }
}
