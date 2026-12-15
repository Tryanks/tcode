using System.Text;
using System.Text.Json.Nodes;
using System.IO.Pipes;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class DesktopEndpointTests
{
    private const string Ping = """{"id":7,"payload":{"type":"query","content":{"type":"ping"}}}""";

    [TestMethod]
    public async Task ASlowUpgradeOnlyStartsOneHostForTwoDesktopLaunches()
    {
        using var profile = new TemporaryProfile();
        using var stop = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        await using var host = await ApplicationHost.OpenAsync(profile.Root);
        LocalEndpoint? endpoint = null;
        int launches = 0;
        async Task<NamedPipeClientStream> Launch(string directory, CancellationToken cancel)
        {
            Assert.AreEqual(1, Interlocked.Increment(ref launches));
            await Task.Delay(950, cancel);
            endpoint = new LocalEndpoint(host);
            return await LocalEndpoint.ConnectAsync(directory, 5000, cancel) ?? throw new IOException();
        }
        try
        {
            var first = LocalEndpoint.ConnectOrStartAsync(profile.Root, Launch, stop.Token);
            var second = LocalEndpoint.ConnectOrStartAsync(profile.Root, Launch, stop.Token);
            using var one = await first;
            using var two = await second;
            Assert.IsTrue(one.IsConnected && two.IsConnected);
            Assert.AreEqual(1, launches);
            await LocalEndpoint.DetachAsync(one);
            await LocalEndpoint.DetachAsync(two);
        }
        finally
        {
            if (endpoint != null) await endpoint.DisposeAsync();
        }
    }

    [TestMethod]
    public async Task WaitingForStartupCanBeCancelledWithoutStealingOwnership()
    {
        using var profile = new TemporaryProfile();
        using (var owner = ProfilePaths.TryStart(profile.Root))
        {
            Assert.IsNotNull(owner);
            using var stop = new CancellationTokenSource(TimeSpan.FromMilliseconds(500));
            await Assert.ThrowsAsync<OperationCanceledException>(() =>
                LocalEndpoint.ConnectOrStartAsync(profile.Root, (_, _) => throw new InvalidOperationException(), stop.Token));
            Assert.IsNull(ProfilePaths.TryStart(profile.Root));
        }
        using var retry = ProfilePaths.TryStart(profile.Root);
        Assert.IsNotNull(retry);
    }

    [TestMethod]
    public async Task ClosingTheLastLocalWindowAcknowledgesRemovalBeforeReleasingItsParent()
    {
        using var profile = new TemporaryProfile();
        await using var host = await ApplicationHost.OpenAsync(profile.Root);
        await using var endpoint = new LocalEndpoint(host);
        using var one = await LocalEndpoint.ConnectAsync(profile.Root, 5000);
        using var two = await LocalEndpoint.ConnectAsync(profile.Root, 5000);
        Assert.IsNotNull(one);
        Assert.IsNotNull(two);
        await LocalEndpoint.DetachAsync(one);
        var idle = endpoint.WhenUnused();
        Assert.IsFalse(idle.IsCompleted);
        await LocalEndpoint.DetachAsync(two);
        Assert.IsTrue(idle.IsCompletedSuccessfully);
    }

    [TestMethod]
    public async Task ADetachedOwnerCanReserveTheLastWindowAcknowledgmentForProfileShutdown()
    {
        using var profile = new TemporaryProfile();
        await using var host = await ApplicationHost.OpenAsync(profile.Root);
        await using var endpoint = new LocalEndpoint(host);
        using var sibling = await LocalEndpoint.ConnectAsync(profile.Root, 5000);
        Assert.IsNotNull(sibling);
        var idle = endpoint.WhenUnused(keepLastPipeUntilShutdown: true);
        var leaving = LocalEndpoint.DetachAsync(sibling);
        using (var acknowledgment = await idle.WaitAsync(TimeSpan.FromSeconds(10)))
        {
            Assert.IsNotNull(acknowledgment);
            Assert.IsFalse(leaving.IsCompleted);
        }
        await leaving;
    }

    [TestMethod]
    public async Task TwoWindowsObserveTheSameChangeAndTheSurvivorKeepsTheHostAlive()
    {
        using var profile = new TemporaryProfile();
        bool value;
        await using (var host = await ApplicationHost.OpenAsync(profile.Root))
        await using (var endpoint = new LocalEndpoint(host))
        {
            using var first = await LocalEndpoint.ConnectAsync(profile.Root, 5000);
            using var second = await LocalEndpoint.ConnectAsync(profile.Root, 5000);
            Assert.IsNotNull(first);
            Assert.IsNotNull(second);
            using var reader = new StreamReader(first);
            using var other = new StreamReader(second);
            await SendAsync(first, """{"id":1,"payload":{"type":"subscribe","content":{"topic":{"type":"settings"}}}}""");
            var start = await NextAsync(reader);
            Assert.AreEqual("settings_snapshot", (string?)start["event"]?["type"]);
            value = !((bool?)start["event"]?["content"]?["sidebar_collapsed"] ?? false);
            var request = """{"id":2,"payload":{"type":"command","content":{"type":"set_sidebar_collapsed","content":{"collapsed":VALUE}}}}""";
            await SendAsync(second, request.Replace("VALUE", value ? "true" : "false"));
            Assert.AreEqual("unit", (string?)(await NextAsync(other))["result"]?["Ok"]?["type"]);
            var changed = await NextAsync(reader);
            Assert.AreEqual("settings_replaced", (string?)changed["event"]?["type"]);
            Assert.AreEqual(value, (bool?)changed["event"]?["content"]?["sidebar_collapsed"]);

            var idle = endpoint.WhenUnused();
            first.Dispose();
            await SendAsync(second, Ping);
            Assert.AreEqual("pong", (string?)(await NextAsync(other))["result"]?["Ok"]?["type"]);
            Assert.IsFalse(idle.IsCompleted);
            second.Dispose();
            await idle.WaitAsync(TimeSpan.FromSeconds(10));
        }
        await using var reopened = await ApplicationHost.OpenAsync(profile.Root);
        Assert.AreEqual(value, (bool?)reopened.Settings["sidebar_collapsed"]);
    }

    [TestMethod]
    public async Task AnEndpointThatHasReleasedItsLastWindowDoesNotAdmitAnotherOne()
    {
        using var profile = new TemporaryProfile();
        await using var host = await ApplicationHost.OpenAsync(profile.Root);
        await using var endpoint = new LocalEndpoint(host);
        using var view = await LocalEndpoint.ConnectAsync(profile.Root, 5000);
        Assert.IsNotNull(view);
        var idle = endpoint.WhenUnused();
        Assert.IsFalse(idle.IsCompleted);
        view.Dispose();
        await idle.WaitAsync(TimeSpan.FromSeconds(10));
        using var late = await LocalEndpoint.ConnectAsync(profile.Root, 500);
        Assert.IsNull(late);
    }

    [TestMethod]
    public async Task EndOfStandardInputFlushesEveryResultIncludingAnUnterminatedFinalLine()
    {
        using var profile = new TemporaryProfile();
        await using var host = await ApplicationHost.OpenAsync(profile.Root);
        const int count = 128;
        using var input = new MemoryStream(Encoding.UTF8.GetBytes(string.Join('\n', Enumerable.Range(1, count)
            .Select(id => Ping.Replace("\"id\":7", $"\"id\":{id}")))));
        using var output = new MemoryStream();
        await host.ServeStdioAsync(input, output);
        output.Position = 0;
        using var reader = new StreamReader(output);
        HashSet<int> seen = [];
        for (int i = 0; i < count; i++)
        {
            var packet = await NextAsync(reader);
            Assert.AreEqual("pong", (string?)packet["result"]?["Ok"]?["type"]);
            Assert.IsTrue(seen.Add((int)packet["id"]!));
        }
        Assert.IsNull(await reader.ReadLineAsync());
    }

    private static async Task SendAsync(Stream stream, string message)
    {
        await stream.WriteAsync(Encoding.UTF8.GetBytes(message + "\n"));
        await stream.FlushAsync();
    }

    private static async Task<JsonNode> NextAsync(StreamReader reader)
    {
        var line = await reader.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(10));
        Assert.IsNotNull(line);
        return JsonNode.Parse(line)!["content"]!;
    }
}
