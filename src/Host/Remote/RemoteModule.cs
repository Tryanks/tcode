using System.Text.Json.Nodes;
using Tcode.Remote;

namespace Tcode.Host;

public sealed partial class RemoteModule(Func<HostPeer, Stream, Stream, CancellationToken, Task>? serve = null,
    ushort? port = null, bool? enabled = null, bool pairing = true, bool advertise = true) :
    IHostModule, IRemoteRuntime, IAsyncDisposable
{
    private HostRuntime host = null!;
    private NativeHosting native = null!;

    public void Register(HostRuntime runtime)
    {
        host = runtime;
        host.Remote = this;
        native = new NativeHosting(serve ?? host.ServeAsync, port, enabled, pairing, advertise);
        native.Register(host);
        host.Query("machine", MachineAsync);
        host.Command("control_remote_child", ControlChildAsync);
        native.GroupChanged += CheckMembers;
        RegisterMoves();
    }

    public bool HasMachineLink => native.HasMachineLink;

    public HostPeer? GetSpacePeer(string spaceId) => native.Registry?.SpacePeer(spaceId);

    public bool AllowsTurn(SessionState session, string? spaceId) => native.Access.AllowsTurn(session, spaceId);

    public JsonObject? Policy(string? spaceId) => spaceId == null ? null : GetSpacePeer(spaceId)?.Policy ?? SpacePolicy.New();

    public void FitDraft(SessionState session, HostPeer peer)
    {
        if (Policy(peer.SpaceId) is { } policy) SpacePolicy.Fit(host, policy, session);
    }

    private async Task<JsonObject> MachineAsync(HostCall call)
    {
        var machine = call.Peer.MachineId;
        if (machine == null || !HasMachineLink || native.Registry!.Machine(machine) == null)
            throw new ProtocolException("not_member", "A group machine is required.");
        var body = call.Args["content"] as JsonObject ?? new();
        var kind = call.Args.Required("type");
        var response = kind switch
        {
            "ping" => Wire.Tag("pong"),
            "control" => await IncomingControlAsync(call.Peer, body, call.Cancel),
            "callback" => await ReceiveCallbackAsync(machine, body, call.Cancel),
            "report_taken" => TakeReport(machine, body.Required("child_thread_id")),
            "move_preflight" or "move_begin" or "move_chunk" or "move_abort" or "move_commit" or "move_status"
                => await ArriveAsync(call.Peer, kind, body, call.Cancel),
            _ => throw new ProtocolException("decode_error", "Unknown machine request.")
        };
        if (kind is "control" or "callback" or "report_taken") await host.FlushAsync(call.Cancel);
        return Wire.Tag("machine", response);
    }

    private static IEnumerable<JsonObject> Rows(JsonNode? array) => (array as JsonArray ?? []).OfType<JsonObject>();

    private void Changed(SessionState session)
    {
        session.Meta["updated_at"] = RemoteProtocol.Now;
        host.SessionsDriver?.Refresh(session);
        host.Invalidate("index");
        host.Invalidate("space_index");
        host.Changed();
    }

    public async ValueTask DisposeAsync()
    {
        native.GroupChanged -= CheckMembers;
        stopping.Cancel();
        await StopTransfersAsync();
        await native.DisposeAsync();
        if (checking != null) await checking;
        await Task.WhenAll(background.Values.Select(ObserveAsync));
        dispatchSlots.Dispose();
        stopping.Dispose();
    }
}
