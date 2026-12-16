using System.Buffers.Binary;
using System.Net.Sockets;
using System.Text.Json.Nodes;
using Tcode.Remote;
using static Tcode.Remote.RemoteProtocol;

namespace Tcode.Host;

internal sealed partial class RemoteListener
{
    private async Task OriginalAsync(HostPeer peer, JsonObject target, IrohStream stream, CancellationToken cancel)
    {
        await originalSlots.WaitAsync(cancel);
        try
        {
            OriginalData original;
            try
            {
                original = await host.OpenOriginalAsync(peer, target, cancel);
            }
            catch (Exception e) when (e is ProtocolException or IOException or UnauthorizedAccessException)
            {
                await FinishAsync(stream, new JsonObject
                {
                    ["type"] = "original_failed",
                    ["error"] = (e as ProtocolException ?? new ProtocolException("original_failed", e.Message)).ToJson()
                }, cancel);
                return;
            }

            await using var source = original;
            if (original.Length < 0) throw new InvalidDataException("Invalid source length.");
            var metadata = new JsonObject { ["type"] = "original_ready", ["len"] = original.Length, ["mime"] = original.Mime };
            if (original.Width is int width && original.Height is int height)
                metadata["dimensions"] = new JsonArray(width, height);
            await WriteAsync(stream, metadata, cancel);
            var prefix = new byte[8];
            BinaryPrimitives.WriteInt64BigEndian(prefix, original.Length);
            await stream.WriteAsync(prefix, cancel);
            var buffer = new byte[65536];
            long sent = 0;
            while (true)
            {
                int count = await original.Input.ReadAsync(buffer, cancel);
                if (count == 0) break;
                if (count > original.Length - sent) throw new IOException("Original exceeded its declared length.");
                await stream.WriteAsync(buffer.AsMemory(0, count), cancel);
                sent += count;
            }
            if (sent != original.Length) throw new EndOfStreamException("Original ended early.");
            await FinishAsync(stream, new JsonObject { ["type"] = "original_complete" }, cancel);
        }
        finally { originalSlots.Release(); }
    }

    private async Task TunnelAsync(Attachment active, HostPeer peer, JsonObject request,
        BufferedStream input, IrohStream stream, CancellationToken cancel)
    {
        bool editor = request.String("type") == "ssh";
        var feature = editor ? "editor" : "preview";
        if (!peer.Full && (peer.ViewOnly || (bool?)peer.Policy?[feature] != true))
        {
            await RefuseAsync(stream, $"This connection does not allow {feature}.", cancel);
            return;
        }
        if (!active.Tunnels.Wait(0))
        {
            await RefuseAsync(stream, "Too many tunnels.", cancel);
            return;
        }
        try
        {
            if (editor)
            {
                await ssh.ServeAsync(input, stream, cancel);
                return;
            }
            var target = request.String("host");
            var port = (ushort?)request["port"] ?? 0;
            if (!ValidTarget(target, port))
            {
                await RefuseAsync(stream, "Invalid tunnel target.", cancel);
                return;
            }
            using var socket = new TcpClient { NoDelay = true };
            try
            {
                using var timeout = Timeout(cancel, 10);
                await socket.ConnectAsync(target, port, timeout.Token);
            }
            catch (Exception error) when (error is SocketException || error is OperationCanceledException && !cancel.IsCancellationRequested)
            {
                await FinishAsync(stream, RemoteRegistry.Rejected(error.Message, "connect_failed"), cancel);
                return;
            }
            await WriteAsync(stream, new JsonObject { ["type"] = "connected" }, cancel);
            await using var tcp = socket.GetStream();
            using var stop = CancellationTokenSource.CreateLinkedTokenSource(cancel);
            async Task UploadAsync()
            {
                try
                {
                    await input.CopyToAsync(tcp, 16384, stop.Token);
                    socket.Client.Shutdown(SocketShutdown.Send);
                }
                catch { stop.Cancel(); throw; }
            }
            async Task DownloadAsync()
            {
                try
                {
                    await tcp.CopyToAsync(stream, 16384, stop.Token);
                    await stream.FinishAsync(stop.Token);
                }
                catch { stop.Cancel(); throw; }
            }
            await Task.WhenAll(UploadAsync(), DownloadAsync());
        }
        finally { active.Tunnels.Release(); }
    }
}
