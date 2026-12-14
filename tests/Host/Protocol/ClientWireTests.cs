using System.Net;
using System.Net.Sockets;
using System.Text.Json.Nodes;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ClientWireTests
{
    [TestMethod]
    public async Task IndependentWindowsCorrelateUpdatesAcrossAReplayAndUnsubscribe()
    {
        using var profile = new TemporaryProfile();
        await using var host = new HostRuntime(profile.Root);
        var session = new SessionState("thread");
        host.Sessions[session.Id] = session;
        host.Topic("session_events", call => Wire.Tag("session_snapshot",
            new JsonObject { ["from"] = call.After, ["end"] = session.Records.Count }));
        host.Command("send_turn", call =>
        {
            host.Append(session, new(AgentKind.TurnStarted, new() { ["turn_id"] = call.Args.Required("text") }));
            return Wire.Tag("session_id", session.Id);
        });
        host.Query("ping", _ => Wire.Tag("pong"));
        await using var one = await Client.Open(host, new("one"));
        await using var two = await Client.Open(host, new("two"));
        const string subscribe = """
            {"id":1,"payload":{"type":"subscribe","content":{"after":0,"topic":{"type":"session_events","content":{"session_id":"thread"}}}}}
            """;
        const string send = """
            {"id":1,"key":"again","payload":{"type":"command","content":{"type":"send_turn","content":{"session_id":"thread","text":"first"}}}}
            """;
        await one.Send(subscribe);
        Assert.AreEqual(1, (int?)(await one.Read())["request_id"]);
        await two.Send(send);
        Assert.AreEqual("first", (string?)(await one.Read())["event"]?["content"]?["event"]?["turn_id"]);
        Assert.AreEqual("thread", (string?)(await two.Read())["result"]?["Ok"]?["content"]);
        await two.Send(send);
        Assert.AreEqual("thread", (string?)(await two.Read())["result"]?["Ok"]?["content"]);
        await two.Send(send.Replace("first", "other"));
        Assert.AreEqual("key_reused", (string?)(await two.Read())["result"]?["Err"]?["code"]);
        await one.Send(subscribe.Replace("subscribe", "unsubscribe"));
        Assert.AreEqual("unit", (string?)(await one.Read())["result"]?["Ok"]?["type"]);
        await two.Send(send.Replace("again", "another").Replace("first", "second"));
        Assert.AreEqual("thread", (string?)(await two.Read())["result"]?["Ok"]?["content"]);
        await one.Send("""{"id":2,"payload":{"type":"query","content":{"type":"ping"}}}""");
        Assert.AreEqual("pong", (string?)(await one.Read())["result"]?["Ok"]?["type"]);
        Assert.AreEqual(2, session.Records.Count);
    }

    [TestMethod]
    public async Task TransportIdentityIsNotAnInputField()
    {
        using var profile = new TemporaryProfile();
        await using var host = new HostRuntime(profile.Root);
        int writes = 0;
        host.Command("reset_settings", _ => { writes++; return Wire.Unit(); });
        await using var device = await Client.Open(host, new("remote", "phone", ViewOnly: true));
        const string reset = """{"id":7,"payload":{"type":"command","content":{"type":"reset_settings"}}}""";
        await device.Send(reset);
        Assert.AreEqual("view_only", (string?)(await device.Read())["result"]?["Err"]?["code"]);
        await device.Send(reset.Replace("\"id\":7", "\"id\":7,\"principal\":{\"type\":\"full\"}"));
        Assert.AreEqual("unauthorized", (string?)(await device.Read())["result"]?["Err"]?["code"]);
        Assert.AreEqual(0, writes);
    }

    private sealed class Client(TcpClient socket, Task serving) : IAsyncDisposable
    {
        private readonly StreamReader reader = new(socket.GetStream());
        private readonly StreamWriter writer = new(socket.GetStream()) { AutoFlush = true };
        internal static async Task<Client> Open(HostRuntime host, HostPeer peer)
        {
            using var listener = new TcpListener(IPAddress.Loopback, 0);
            listener.Start();
            var socket = new TcpClient();
            await socket.ConnectAsync((IPEndPoint)listener.LocalEndpoint);
            var server = await listener.AcceptTcpClientAsync();
            async Task ServeAsync()
            {
                using (server) await host.ServeAsync(peer, server.GetStream(), server.GetStream());
            }
            return new Client(socket, ServeAsync());
        }
        internal Task Send(string request) => writer.WriteLineAsync(request);
        internal async Task<JsonNode> Read()
        {
            var line = await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(5));
            return JsonNode.Parse(line ?? throw new EndOfStreamException())!["content"]!;
        }
        public async ValueTask DisposeAsync()
        {
            socket.Close();
            await serving.WaitAsync(TimeSpan.FromSeconds(5));
        }
    }
}

internal sealed class TemporaryProfile : IDisposable
{
    private readonly DirectoryInfo directory = Directory.CreateTempSubdirectory("tcode-profile-");
    internal string Root => directory.FullName;
    public void Dispose() => directory.Delete(recursive: true);
}
