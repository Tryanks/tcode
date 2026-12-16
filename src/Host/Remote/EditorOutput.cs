using Microsoft.DevTunnels.Ssh;
using Microsoft.DevTunnels.Ssh.IO;
using Microsoft.DevTunnels.Ssh.Messages;
using Microsoft.DevTunnels.Ssh.Services;
using SshBuffer = Microsoft.DevTunnels.Ssh.Buffer;

namespace Tcode.Host;

internal sealed class EditorOutput(SshChannel channel) : SshService(channel.Session)
{
    private sealed class StandardError(SshBuffer data) : ChannelMessage
    {
        public override byte MessageType => 95;

        protected override void OnWrite(ref SshDataWriter writer)
        {
            base.OnWrite(ref writer);
            writer.Write(1u);
            writer.WriteBinary(data);
        }
    }

    private readonly Lock gate = new();
    private uint window = channel.OpenMessage.MaxWindowSize;
    private TaskCompletionSource? resumed;

    internal void Grant(uint bytes)
    {
        lock (gate)
        {
            window = checked(window + bytes);
            if (window == 0) return;
            resumed?.TrySetResult();
            resumed = null;
        }
    }

    private async ValueTask<int> ReserveAsync(int requested, CancellationToken cancel)
    {
        while (true)
        {
            Task available;
            lock (gate)
            {
                if (window > 0)
                {
                    var count = Math.Min(window, (uint)requested);
                    window -= count;
                    return (int)count;
                }
                resumed ??= new(TaskCreationOptions.RunContinuationsAsynchronously);
                available = resumed.Task;
            }
            await available.WaitAsync(cancel);
        }
    }

    internal async Task CopyAsync(Stream pipe, bool error, CancellationToken cancel)
    {
        if (channel.MaxPacketSize == 0) throw new InvalidDataException("Missing SSH channel packet size.");
        var bytes = new byte[channel.MaxPacketSize];
        var buffer = SshBuffer.From(bytes);
        int read;
        while ((read = await pipe.ReadAsync(bytes, cancel)) != 0)
        {
            for (var offset = 0; offset < read;)
            {
                var count = await ReserveAsync(read - offset, cancel);
                var packet = buffer.Slice(offset, count);
                ChannelMessage message = error ? new StandardError(packet) : new ChannelDataMessage { Data = packet };
                message.RecipientChannel = channel.RemoteChannelId;
                await SendMessageAsync(message, cancel);
                offset += count;
            }
        }
    }
}
