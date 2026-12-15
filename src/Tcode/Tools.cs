using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private enum ToolPage { Terminal, Changes, PullRequests, Preview, Tasks, Agents }

    [State] public partial long ToolRevision { get; set; }

    private string subscribedThread = "";
    private bool toolsMounted;
    private JsonNode? gitStatus;
    private JsonNode? previewSession;
    private JsonArray? devServers;
    private readonly List<string> subscribedToolTopics = [];
    private bool ToolAllowed(string permission) => Scope?["type"]?.ToString() != "space"
        || (bool?)Scope?["content"]?["policy"]?[permission] == true;

    private Node ToolsView() => new ToolSurface(this).AlignSelf(Align.Stretch).Grow();

    private sealed class ToolSurface(Workspace workspace) : Component
    {
        protected override Node Build()
        {
            workspace.toolsMounted = true;
            workspace.ConnectTools(workspace.SessionId);
            return Show(() => workspace.SelectedTool == ToolPage.Terminal,
                workspace.TerminalView, workspace.SideToolPanel).Grow();
        }

        protected override void OnUnmount()
        {
            workspace.toolsMounted = false;
            workspace.DisconnectTools();
            base.OnUnmount();
        }
    }

    private static string ToolString(JsonNode? node, string key) => node?[key]?.ToString() ?? "";
    private static bool ToolBool(JsonNode? node, string key) => node?[key]?.GetValue<bool>() ?? false;
    private static IEnumerable<JsonNode> ToolItems(JsonNode? node) =>
        node is JsonArray array ? array.OfType<JsonNode>() : [];
    private static JsonObject ToolSession(string id) => new() { ["session_id"] = id };

    private void ConnectTools(string thread)
    {
        if (!toolsMounted || thread.Length == 0 || subscribedThread == thread)
            return;
        DisconnectTools();
        subscribedThread = thread;
        if (ToolAllowed("preview"))
        {
            subscribedToolTopics.Add("preview_session");
            subscribedToolTopics.Add("dev_servers");
        }
        foreach (var topic in subscribedToolTopics)
            Subscribe(topic, ToolSession(thread));
        UpdateTerminalSubscriptions(SessionStatus);
    }

    private void DisconnectTools()
    {
        foreach (var id in terminalFrames.Keys)
            Unsubscribe("terminal", new() { ["terminal_id"] = id });
        terminalFrames.Clear();
        terminalPanes = "";
        viewedTerminal = null;
        terminalLayout = "";
        if (subscribedThread.Length > 0)
            foreach (var topic in subscribedToolTopics)
                Unsubscribe(topic, ToolSession(subscribedThread));
        subscribedToolTopics.Clear();
        subscribedThread = "";
    }

    private void ResetTools()
    {
        DisconnectTools();
        gitStatus = null;
        devServers = null;
        previewSession = null;
        PreviewAddress = "";
        ClearGit();
        ClearPullRequests();
        ToolRevision++;
    }

    private void OnToolsEvent(JsonNode envelope)
    {
        if (SessionId.Length == 0) return;
        if (ToolString(envelope["event"], "type") == "git_status_replaced" &&
            ToolString(envelope["topic"]?["content"], "session_id") == SessionId)
        {
            gitStatus = envelope["event"]?["content"];
            ToolRevision++;
            return;
        }
        if (!toolsMounted) return;
        ConnectTools(SessionId);
        var topic = envelope["topic"];
        if (ToolString(topic, "type") == "preview" &&
            ToolString(topic?["content"]?["client"], "id") != previewClientId)
            return;
        var message = envelope["event"];
        var item = message?["content"];
        if (item is null)
            return;
        var thread = ToolString(topic?["content"], "session_id");
        if (thread.Length > 0 && thread != subscribedThread)
            return;
        switch (ToolString(message, "type"))
        {
            case "terminal_frame":
            case "terminal_delta":
                UpdateTerminal(item);
                break;
            case "session_status_replaced":
                UpdateTerminalSubscriptions(item);
                break;
            case "preview_request":
                _ = HandlePreviewRequest(item);
                return;
            case "preview_request_cancelled":
                CancelPreviewRequest(item);
                return;
            case "preview_session_replaced":
                previewSession = item;
                ClaimPreview(false);
                break;
            case "dev_servers_replaced":
                devServers = item.AsArray();
                break;
            default:
                return;
        }
        ToolRevision++;
    }

    private IPreviewSurface? previewSurface;
    private string? previewSlot;
    private (string Intended, string? Previous)? previewNavigation;
    private void SetPreviewReady(bool ready) => PreviewReady = ready;
    [State] public partial bool PreviewReady { get; set; }
    [State] public partial string PreviewAddress { get; set; } = "";

    private Node PreviewView() => Show(() =>
    {
        _ = Revision;
        return PreviewEnabled && ToolAllowed("preview");
    }, BuildPreview, () => Text(L("browser.disabled_panel")).Wrap());

    [State] private partial bool ShowPreviewServers { get; set; }

    private Node BuildPreview()
    {
        var field = TextField(() => PreviewAddress, value => PreviewAddress = value).Placeholder(L("preview.url_placeholder"))
            .AccessibleName(L("preview.title")).Grow();
        field.OnKeyDown(e =>
        {
            if (e.Key == Key.Enter) { e.Handled = true; _ = OpenPreview(PreviewAddress); }
        });
        Node Action(string icon, string key, Action run) => Design.IconButton(icon, L(key), run, 16, Design.Compact ? 44 : 24);
        var bar = Row(Action("arrow-left", "preview.back", () => previewSurface?.Back()).Enabled(() => PreviewReady),
            Action("arrow-right", "preview.forward", () => previewSurface?.Forward()).Enabled(() => PreviewReady),
            Action("refresh-cw", "preview.reload", () => previewSurface?.Reload()).Enabled(() => PreviewReady),
            field,
            Action("globe", "preview.dev_servers", () => ShowPreviewServers = !ShowPreviewServers),
            Action("copy", "preview.copy_url", () =>
            {
                if (window.Clipboard is { } clipboard) _ = clipboard.SetTextAsync(PreviewAddress);
            }),
            Action("external-link", "preview.open_external", () => _ = OpenExternal(PreviewAddress)),
            Action(DockExpanded ? "minimize" : "maximize", DockExpanded ? "diff.restore_width" : "diff.expand_width",
                () => DockExpanded = !DockExpanded), Action("close", "preview.close", () => CloseTool()))
            .ContextMenu(MenuFlyoutItem(L("preview.stop"), () => previewSurface?.Stop()))
            .AlignItems(Align.Center).Padding(Design.Compact ? 16 : mountedDock?.CoversChat == true ? Math.Max(8, WindowInset) : 8,
                0, HasCaption ? 0 : Design.Compact ? 16 : 8, 0).Height(Design.Compact ? 44 : 40).Gap(4);
        if (HasCaption) bar.Add(Design.Caption(40));
        return Column(bar, Show(() => ShowPreviewServers, () => Dynamic(() =>
        {
            _ = ToolRevision;
            var rows = Column(Text(L("preview.dev_servers")).FontSize(12).Color(Design.Muted)).Padding(10).Gap(5);
            if (devServers is not { Count: > 0 }) rows.Add(Text(L("preview.no_dev_servers")).FontSize(13).Color(Design.Muted));
            foreach (var server in ToolItems(devServers))
            {
                string port = ToolString(server, "port");
                rows.Add(SubtleButton($"{ToolString(server, "process")} · {port}", () =>
                {
                    ShowPreviewServers = false;
                    _ = OpenPreview($"http://localhost:{port}/");
                }).Enabled(!OperatingSystem.IsBrowser()));
            }
            return rows;
        })),
        Dynamic(() =>
        {
            _ = ToolRevision;
            if (previewSession?["renderer"] is not JsonNode renderer || ToolString(renderer, "id") == previewClientId) return null;
            var rows = Column(Text(L("preview.elsewhere").Replace("%{device}", ToolString(renderer, "name"))).Wrap()).Padding(8).Gap(4);
            foreach (var tab in ToolItems(previewSession?["tabs"]))
            {
                string url = ToolString(tab, "url");
                if (url.Length > 0) rows.Add(SubtleButton(url, () => _ = OpenPreview(url)));
            }
            if (previewSurface is IPreviewScript && !ViewOnly) rows.Add(SubtleButton(L("preview.show_here"), () => ClaimPreview(true)));
            return rows;
        }), Show(() => IsLocalHost || Online, () =>
        {
            var frame = Column(new PreviewViewport(this).AlignSelf(Align.Stretch).Grow())
                .AlignItems(Align.Stretch).Grow().Padding(1).Border(1, Design.Border).CornerRadius(10).Clip();
            int margin = OperatingSystem.IsAndroid() ? 0 : 8;
            return Column(frame).AlignItems(Align.Stretch).Grow().Padding(margin, margin, margin, margin);
        })
            .AlignSelf(Align.Stretch).Grow()).AlignItems(Align.Stretch).Background(Design.Paper).Grow();
    }

    private async Task OpenPreview(string value)
    {
        var surface = previewSurface;
        if (surface == null)
        {
            if (IsLocalHost || OperatingSystem.IsBrowser()) await OpenExternal(value);
            else Error = L("preview.remote_isolation_unavailable");
            return;
        }
        try
        {
            NavigatePreview(surface, value);
        }
        catch (Exception ex) { Error = ex.Message; }
    }

    private Uri? PreviewUri(string value)
    {
        string address = value.Trim();
        if (ushort.TryParse(address, out ushort port) && port > 0)
            address = $"http://localhost:{port}/";
        else if (address.StartsWith("localhost:", StringComparison.OrdinalIgnoreCase))
            address = "http://" + address;
        if (!Uri.TryCreate(address, UriKind.Absolute, out var uri) || uri.Scheme is not ("http" or "https"))
        {
            Error = L("preview.url_placeholder");
            return null;
        }
        if (uri.IsLoopback && OperatingSystem.IsBrowser())
        {
            Error = L("preview.external_unavailable");
            return null;
        }
        return uri;
    }

    private async Task OpenExternal(string value)
    {
        if (PreviewUri(value) is not { } uri)
            return;
        try
        {
            var target = await RoutePreview(uri);
            if (!await UriLauncher.Open(target))
                Error = L("preview.unavailable");
        }
        catch (Exception ex) { Error = ex.Message; }
    }

    private void NavigatePreview(IPreviewSurface surface, string value)
    {
        if (PreviewUri(value) is not { } uri)
            throw new InvalidOperationException(Error);
        if (!IsLocalHost && previewSlot == null)
            throw new InvalidOperationException(L("preview.remote_isolation_unavailable"));
        if (surface != previewSurface)
            return;
        previewNavigation = (uri.AbsoluteUri, surface.Address);
        PreviewAddress = uri.AbsoluteUri;
        surface.Navigate(uri.AbsoluteUri);
    }

    private async Task<string> RoutePreview(Uri uri)
    {
        if (!uri.IsLoopback || IsLocalHost)
            return uri.AbsoluteUri;
        if (!ToolAllowed("preview") || connection == null || previewSlot == null)
            throw new InvalidOperationException(L("preview.external_unavailable"));
        return await connection.RoutePreviewAsync(uri.AbsoluteUri, previewSlot);
    }
}
