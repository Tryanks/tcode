using System.Text.Json.Nodes;
using System.Threading.Channels;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.ToolValues;

namespace Tcode.Host.Tests;

internal sealed class ToolProfile : IAsyncDisposable
{
    public HostRuntime Host { get; }
    public readonly HostPeer First = new("desktop"), Second = new("tablet", DeviceId: "tablet");
    public readonly string Root = Directory.CreateTempSubdirectory("tcode-tools-").FullName;
    public PreviewBroker Browser { get; }
    private readonly DevelopmentServers developmentServers;
    private readonly TerminalWorkspaces terminals;
    private readonly TerminalCommandFeed commands;
    private readonly CancellationTokenSource timeout = new(TimeSpan.FromSeconds(30));

    public ToolProfile()
    {
        Host = new HostRuntime(Root);
        terminals = new TerminalWorkspaces(Host);
        commands = new TerminalCommandFeed(Host);
        Browser = new PreviewBroker(Host);
        developmentServers = new DevelopmentServers(Host);
    }

    public SessionState Add(string id = "a", string project = "project", string provider = "codex")
    {
        var state = new SessionState(id);
        state.Meta["provider"] = provider;
        state.Meta["project_id"] = project;
        state.Meta["cwd"] = Root;
        state.Meta["title"] = id;
        Host.Projects[project] = new() { ["name"] = project, ["root"] = Root, ["id"] = project };
        Host.Sessions.Add(id, state);
        return state;
    }

    public Task<JsonObject> Command(string name, JsonObject args, HostPeer? peer = null)
        => Host.InvokeAsync(peer ?? First, "command", name, args, timeout.Token);

    public Task<JsonObject> Snapshot(string name, JsonObject args, HostPeer? peer = null)
        => Host.InvokeAsync(peer ?? First, "subscribe", name, args, timeout.Token);

    public async Task<ChannelReader<JsonObject>> Listen(string name, JsonObject args, HostPeer? peer = null)
    {
        var events = Channel.CreateUnbounded<JsonObject>();
        await Host.OnHostAsync(() => Host.Subscribe(new(peer ?? First, name, args, timeout.Token),
            message => events.Writer.TryWrite(message)));
        return events.Reader;
    }

    public async Task<JsonObject> Next(ChannelReader<JsonObject> events, Func<JsonObject, bool> match)
    {
        while (true)
        {
            var item = await events.ReadAsync(timeout.Token);
            if (match(item)) return item;
        }
    }

    public async Task WaitUntil(Func<bool> condition)
    {
        while (!await Host.OnHostAsync(condition)) await Task.Delay(20, timeout.Token);
    }

    public static async Task Rejected(string code, Func<Task> operation)
    {
        var error = await Assert.ThrowsExactlyAsync<ProtocolException>(operation);
        Assert.AreEqual(code, error.Code);
    }

    public static string Rows(JsonNode? rows)
        => string.Join('\n', Objects(rows).Select(row => string.Concat(Objects(row["cells"])
            .Where(c => Text(c["width"]) != "spacer").Select(c => Text(c["text"]) ?? " "))));

    public async ValueTask DisposeAsync()
    {
        await Host.OnHostAsync(async () =>
        {
            Host.Disconnect(First);
            Host.Disconnect(Second);
            Browser.Dispose();
            await developmentServers.DisposeAsync();
            await commands.DisposeAsync();
            await terminals.DisposeAsync();
        });
        await Host.DisposeAsync();
        timeout.Dispose();
        Directory.Delete(Root, true);
    }
}
