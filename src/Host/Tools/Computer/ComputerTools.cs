using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host.Computer;

internal sealed record ComputerSettings(bool Enabled, bool Input, bool Cursor, string Images)
{
    public static ComputerSettings Read(HostRuntime host)
    {
        var config = host.Settings["computer_use"];
        return new(Flag(config?["enabled"]), Flag(config?["allow_input"], true), Flag(config?["show_agent_cursor"], true),
            Text(config?["image_mode"]) ?? "auto");
    }

    public (bool Always, bool Sparse, string? Warning) Permissions(string? mode, bool capture)
    {
        if (!OperatingSystem.IsMacOS() && !OperatingSystem.IsWindows()) throw ComputerTools.Unsupported();
        var permissions = ComputerUsePermissions.Status()["status"];
        bool accessibility = Flag(permissions?["accessibility"], true);
        bool recording = Flag(permissions?["screen_recording"], true);
        bool always = capture && Images != "never" && (Images == "always" || mode is "visual" or "fused");
        if (mode != "visual" && !accessibility || always && !recording)
        {
            if (ComputerUsePermissions.CodeChangedOnDisk())
                throw new ProtocolException("stale_application", "Tcode changed on disk. Restart it to apply its existing permissions.");
            string needed = !accessibility && mode != "visual" ? "Accessibility" : "Screen Recording";
            throw new ProtocolException("permission_denied", $"Grant {needed} in Settings → Computer Use.");
        }
        return (always, capture && recording && Images == "auto",
            !recording && Images == "auto" ? "Screen Recording is unavailable. Only accessibility data is shown." : null);
    }
}

internal sealed class ComputerTools : IDisposable
{
    private sealed class Client(SessionState session, string? space) : IDisposable
    {
        public SessionState Owner => session;
        public string? Space => space;
        public readonly ComputerSession Tools = new();
        public readonly SemaphoreSlim Gate = new(1);
        public readonly CancellationTokenSource Stopping = new();

        public void Dispose()
        {
            Stopping.Cancel();
            Stopping.Dispose();
        }
    }

    private readonly HostRuntime host;
    private readonly Dictionary<string, Client> clients = [];
    private ComputerSettings settings;

    public ComputerTools(HostRuntime host)
    {
        this.host = host;
        settings = ComputerSettings.Read(host);
        host.Query("computer_use_permissions", _ => Wire.Tag("computer_use_permissions", ComputerUsePermissions.Status()));
        host.SettingsChanged += Refresh;
    }

    private void Refresh()
    {
        var current = ComputerSettings.Read(host);
        foreach (var (id, client) in clients.ToArray())
        {
            if (current != settings) { Remove(id); continue; }
            try
            {
                var peer = host.CallerPeer(client.Owner);
                if (peer.SpaceId != client.Space || peer.SpaceId != null && !Flag(peer.Policy?["computer_use"])) Remove(id);
            }
            catch (ProtocolException) { Remove(id); }
        }
        settings = current;
    }

    public async Task<McpReply> InvokeAsync(SessionState session, string tool, JsonObject args, CancellationToken cancel)
    {
        var peer = host.CallerPeer(session);
        if (!settings.Enabled || peer.SpaceId != null && !Flag(peer.Policy?["computer_use"]))
            throw new ProtocolException("permission_denied", "Computer use is disabled for this thread.");
        if (!clients.TryGetValue(session.Id, out var client) || client.Owner != session || client.Space != peer.SpaceId)
        {
            Remove(session.Id);
            clients[session.Id] = client = new(session, peer.SpaceId);
        }
        using var operation = CancellationTokenSource.CreateLinkedTokenSource(cancel, client.Stopping.Token);
        var token = operation.Token;
        await client.Gate.WaitAsync(token);
        try
        {
            var current = settings;
            var reply = await Task.Run(() => client.Tools.Run(tool, args, current, token), token);
            token.ThrowIfCancellationRequested();
            var active = host.CallerPeer(session);
            if (active.SpaceId != peer.SpaceId || active.SpaceId != null && !Flag(active.Policy?["computer_use"]))
                throw new ProtocolException("permission_denied", "The space changed during this request.");
            return reply;
        }
        finally { client.Gate.Release(); }
    }

    public void Remove(string session)
    {
        if (clients.Remove(session, out var client)) client.Dispose();
    }

    public void Dispose()
    {
        host.SettingsChanged -= Refresh;
        foreach (var client in clients.Values) client.Dispose();
        clients.Clear();
    }

    internal static ProtocolException Unsupported() => new("unsupported_platform", "computer use is unsupported on this platform");

    internal static IDesktopSurface Platform() => OperatingSystem.IsWindows() ? new WindowsDesktop()
        : OperatingSystem.IsMacOS() ? new MacDesktop() : throw Unsupported();

    public static Task<string> SmokeAsync(CancellationToken cancel, int? processId) => Task.Run(() =>
    {
        var text = new StringBuilder();
        try
        {
            var platform = Platform();
            var roots = platform.Windows(cancel, processId);
            bool canRead = Flag(ComputerUsePermissions.Status()["status"]?["accessibility"], true);
            text.Append($"cu-smoke: {roots.Count} root(s)\n");
            int number = 0, observed = 0;
            foreach (var root in roots.Take(20))
            {
                cancel.ThrowIfCancellationRequested();
                string detail;
                if (!canRead) detail = "Accessibility permission is required.";
                else
                {
                    try
                    {
                        var tree = new AccessibilityTree(platform.Observe(root, cancel));
                        detail = $"{tree.Count} node(s), text_sparse={tree.TextSparse.ToString().ToLowerInvariant()}";
                        observed++;
                    }
                    catch (Exception e) when (e is not OperationCanceledException) { detail = $"observe failed: {e.Message}"; }
                }
                text.Append($"  [@r{++number}] {root.App} pid={root.Pid} kind={root.Kind} frame={root.Frame.W:0}x{root.Frame.H:0} title={UiNode.Quote(root.Title)} -> {detail}\n");
            }
            text.Append(processId == null || observed > 0 ? "cu-smoke: PASS\n" : "cu-smoke: no window observed\n");
        }
        catch (Exception e) when (e is not OperationCanceledException)
        {
            text.Append($"cu-smoke: list_roots failed: {e.Message}\n");
        }
        return text.ToString();
    }, cancel);
}
