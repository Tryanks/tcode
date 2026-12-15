using System.Buffers.Binary;
using System.Text;
using Microsoft.DevTunnels.Ssh;
using Microsoft.DevTunnels.Ssh.IO;
using Microsoft.DevTunnels.Ssh.Messages;
using SshBuffer = Microsoft.DevTunnels.Ssh.Buffer;

namespace Tcode.Host.Tests;

public partial class NativeHostingTests
{
    private sealed class ExtendedData : ChannelMessage
    {
        public override byte MessageType => 95;
        public SshBuffer Data { get; private set; }

        protected override void OnRead(ref SshDataReader reader)
        {
            base.OnRead(ref reader);
            Assert.AreEqual(1u, reader.ReadUInt32());
            Data = reader.ReadBinary();
        }
    }

    private sealed class EditorClient(SshSessionConfiguration config)
        : SshClientSession(config, new System.Diagnostics.TraceSource("Tcode.Test"))
    {
        public MemoryStream Diagnostics { get; } = new();

        protected override Task HandleMessageAsync(SshMessage message, CancellationToken cancellation)
        {
            if (message is not ExtendedData error) return base.HandleMessageAsync(message, cancellation);
            Diagnostics.Write(error.Data.Span);
            Channels.Single(channel => channel.ChannelId == error.RecipientChannel).AdjustWindow((uint)error.Data.Count);
            return Task.CompletedTask;
        }
    }

    [TestMethod]
    public Task EditorKeepsDiagnosticsOutOfBinaryFramesAcrossWindowAdjustments() => WithEditorAsync(async session =>
    {
        using var channel = await session.OpenChannelAsync(Cancel);
        await using var shell = new SshStream(channel);
        var status = new TaskCompletionSource<uint?>(TaskCreationOptions.RunContinuationsAsynchronously);
        channel.Closed += (_, e) => status.TrySetResult(e.ExitStatus);
        var path = Path.Join(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : ""));
        var command = new CommandRequestMessage($"\"{path}\" --editor-streams") { WantReply = true };
        Assert.IsTrue(await channel.RequestAsync(command, Cancel));
        using var frames = new MemoryStream();
        await shell.CopyToAsync(frames, Cancel);
        Assert.AreEqual(7u, await status.Task.WaitAsync(Cancel));
        Assert.AreEqual(1_048_607L, frames.Length);
        Assert.IsFalse(frames.ToArray().AsSpan().ContainsAnyExcept((byte)0));
        Assert.AreEqual(1_048_593L, session.Diagnostics.Length);
        Assert.IsFalse(session.Diagnostics.ToArray().AsSpan().ContainsAnyExcept((byte)'!'));
    });

    private sealed class Resize : ChannelRequestMessage
    {
        public Resize() { RequestType = "window-change"; WantReply = true; }

        protected override void OnWrite(ref SshDataWriter writer)
        {
            base.OnWrite(ref writer);
            writer.Write(110u);
            writer.Write(40u);
            writer.Write(0u);
            writer.Write(0u);
        }
    }

    [TestMethod]
    public Task EditorPtyReceivesResizesAndReturnsExitStatus() => WithEditorAsync(async session =>
    {
        using var channel = await session.OpenChannelAsync(Cancel);
        await using var shell = new SshStream(channel);
        var status = new TaskCompletionSource<uint?>(TaskCreationOptions.RunContinuationsAsynchronously);
        channel.Closed += (_, e) => status.TrySetResult(e.ExitStatus);
        Assert.IsTrue(await channel.RequestAsync(new TerminalRequestMessage
            { Term = "xterm-256color", Rows = 24, Columns = 80, WantReply = true }, Cancel));
        Assert.IsTrue(await channel.RequestAsync(new Resize(), Cancel));
        var command = OperatingSystem.IsWindows() ? "echo size & exit 7" : "stty size; exit 7";
        Assert.IsTrue(await channel.RequestAsync(new CommandRequestMessage(command) { WantReply = true }, Cancel));
        var expected = OperatingSystem.IsWindows() ? "size" : "40 110";
        using var output = new MemoryStream();
        await shell.CopyToAsync(output, Cancel);
        StringAssert.Contains(Encoding.UTF8.GetString(output.ToArray()), expected);
        Assert.AreEqual(7u, await status.Task.WaitAsync(Cancel));
    });

    private sealed class Subsystem : ChannelRequestMessage
    {
        public Subsystem() { RequestType = "subsystem"; WantReply = true; }

        protected override void OnWrite(ref SshDataWriter writer)
        {
            base.OnWrite(ref writer);
            writer.Write("sftp", Encoding.UTF8);
        }
    }

    [TestMethod]
    public Task EditorSftpExchangesFilesWithinAnAuthenticatedSession() => WithEditorAsync(async session =>
    {
        using var channel = await session.OpenChannelAsync(Cancel);
        await using var sftp = new SshStream(channel);
        Assert.IsTrue(await channel.RequestAsync(new Subsystem(), Cancel));
        uint sequence = 0;
        async Task<SshDataReader> Request(byte type, byte expected, params object[] fields)
        {
            var request = new SshDataWriter(new SshBuffer(4096));
            request.Write(0u);
            request.Write(type);
            var id = type == 1 ? 3u : ++sequence;
            request.Write(id);
            foreach (var field in fields)
            {
                switch (field)
                {
                    case string name: request.Write(name, Encoding.UTF8); break;
                    case uint value: request.Write(value); break;
                    case ulong offset: request.Write(offset); break;
                    case SshBuffer data: request.WriteBinary(data); break;
                    default: throw new ArgumentException(nameof(fields));
                }
            }
            var packet = request.ToBuffer();
            BinaryPrimitives.WriteInt32BigEndian(packet.Span, packet.Count - 4);
            await sftp.WriteAsync(packet.Memory, Cancel);
            var size = new byte[4];
            await sftp.ReadExactlyAsync(size, Cancel);
            int length = BinaryPrimitives.ReadInt32BigEndian(size);
            Assert.IsTrue(length is >= 5 and <= 65536);
            var response = new SshBuffer(length);
            await sftp.ReadExactlyAsync(response.Memory, Cancel);
            var result = new SshDataReader(response);
            var kind = result.ReadByte();
            Assert.AreEqual(id, result.ReadUInt32());
            if (kind == 101)
            {
                var code = result.ReadUInt32();
                Assert.AreEqual(0u, code, result.ReadString(Encoding.UTF8));
            }
            Assert.AreEqual(expected, kind);
            return result;
        }

        var data = SshBuffer.From("editor data"u8.ToArray());
        string original = Folder("第一份.txt").Replace('\\', '/');
        if (OperatingSystem.IsWindows()) original = "/" + original;
        string moved = original + ".renamed";
        await Request(1, 2);
        var writeHandle = (await Request(3, 102, original, 26u, 0u)).ReadBinary();
        await Request(6, 101, writeHandle, 0ul, data);
        await Request(4, 101, writeHandle);
        Assert.AreEqual("editor data", await File.ReadAllTextAsync(Folder("第一份.txt"), Cancel));
        await Request(18, 101, original, moved);
        await Request(17, 105, moved);
        var canonical = await Request(16, 104, moved);
        Assert.AreEqual(1u, canonical.ReadUInt32());
        Assert.AreEqual(moved, canonical.ReadString(Encoding.UTF8));
        var readHandle = (await Request(3, 102, moved, 1u, 0u)).ReadBinary();
        var bytes = (await Request(5, 103, readHandle, 0ul, 1024u)).ReadBinary();
        CollectionAssert.AreEqual(data.ToArray(), bytes.ToArray());
        await Request(4, 101, readHandle);
        var directory = (await Request(11, 102, moved[..moved.LastIndexOf('/')])).ReadBinary();
        var listing = await Request(12, 104, directory);
        Assert.IsGreaterThan(0u, listing.ReadUInt32());
        await Request(4, 101, directory);
        await Request(13, 101, moved);
        Assert.IsFalse(File.Exists(Folder("第一份.txt.renamed")));
    });
}
