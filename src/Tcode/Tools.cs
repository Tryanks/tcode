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
        if (ToolAllowed("preview") && ToolString(Scope, "type") != "space")
            Subscribe("preview_session", ToolSession(thread));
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
        if (subscribedThread.Length > 0) Unsubscribe("preview_session", ToolSession(subscribedThread));
        subscribedThread = "";
    }

    private void ResetTools()
    {
        DisconnectTools();
        gitStatus = null;
        ShowPreviewServers = false;
        devServers = null;
        ResetPreview();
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
            case "preview_session_replaced":
                PreviewSessionChanged(item);
                break;
            case "dev_servers_replaced":
                devServers = item.AsArray();
                break;
            default:
                return;
        }
        ToolRevision++;
    }

    private PreviewPage? previewPage => previewViewport?.Page;
    private string? previewSlot => previewViewport?.Page?.Slot;
    private void SetPreviewReady(bool ready) => PreviewReady = ready;
    [State] public partial bool PreviewReady { get; set; }
    [State] public partial string PreviewAddress { get; set; } = "";

    private Node PreviewView() => Show(() =>
    {
        _ = Revision;
        return PreviewEnabled && ToolAllowed("preview");
    }, BuildPreview, () => Text(L("browser.disabled_panel")).Wrap());

    [State] private partial bool ShowPreviewServers { get; set; }

    private Node PreviewBar(bool narrow)
    {
        var field = TextField(() => PreviewAddress, value => PreviewAddress = value)
            .Placeholder(L("preview.url_placeholder")).AccessibleName(L("preview.title")).MinWidth(0).Grow();
        field.OnKeyDown(e =>
        {
            if (e.Key == Key.Enter) { e.Handled = true; _ = OpenPreview(PreviewAddress); }
        });
        Node Action(string icon, string key, Action run)
        {
            var button = Design.IconButton(icon, L(key), run, 16, Design.Compact ? 44 : 24);
            // Seven controls share the second row between the safe-area insets.
            return Design.Compact
                ? button.Width(() => Math.Min(44, (window.Size.Width - window.SafeAreaInsets.Horizontal - 28) / 7))
                : button;
        }
        var back = Action("arrow-left", "preview.back", () => previewPage?.Control(page => page.Back())).Enabled(() => PreviewReady);
        var forward = Action("arrow-right", "preview.forward", () => previewPage?.Control(page => page.Forward())).Enabled(() => PreviewReady);
        var reload = Action("refresh-cw", "preview.reload", () => previewPage?.Control(page => page.Reload())).Enabled(() => PreviewReady);
        var stop = Action("square", "preview.stop", () => previewPage?.Control(page => page.Stop())).Enabled(() => PreviewReady);
        var servers = Action("globe", "preview.dev_servers", () => ShowPreviewServers = !ShowPreviewServers);
        var copy = Action("copy", "preview.copy_url", () =>
        {
            if (window.Clipboard is { } clipboard) _ = clipboard.SetTextAsync(PreviewAddress);
        });
        var external = Action("external-link", "preview.open_external", () => _ = OpenExternal(PreviewAddress));
        var close = Action("close", Design.Compact ? "preview.close_compact" : "preview.close", () => CloseTool());
        Node Expand() => Action(DockExpanded ? "minimize" : "maximize",
            DockExpanded ? "diff.restore_width" : "diff.expand_width", () => DockExpanded = !DockExpanded);
        float left = mountedDock?.CoversChat == true ? Math.Max(8, WindowInset) : 8;
        if (narrow)
        {
            var address = Row(field, reload).AlignItems(Align.Center).Height(44).Gap(4)
                .Padding(left, 0, HasCaption ? 0 : 8, 0);
            if (!Design.Compact) address.Add(Expand());
            if (HasCaption) address.Add(Design.Caption(44));
            var actions = Row(back, forward, stop, Spacer().Grow(), servers, copy, external, close)
                .AlignItems(Align.Center).Height(Design.Compact ? 44 : 32).Padding(8, 0).Gap(2);
            return Column(address, actions).AlignItems(Align.Stretch);
        }
        var bar = Row(back, forward, reload, stop, field, servers, copy, external, Expand(), close)
            .ContextMenu(MenuFlyoutItem(L("preview.stop"), () => previewPage?.Control(page => page.Stop())))
            .AlignItems(Align.Center).Padding(left, 0, HasCaption ? 0 : 8, 0).Height(40).Gap(4);
        if (HasCaption) bar.Add(Design.Caption(40));
        return bar;
    }

    private Node BuildPreview()
    {
        var bar = Show(() => Design.Compact || (mountedDock?.SideWidth ?? window.Size.Width) < 430 + (HasCaption ? Design.CaptionWidth : 0),
            () => PreviewBar(true), () => PreviewBar(false));
        return Column(bar, Show(() => ShowPreviewServers && Online, () => Dynamic(PreviewServers)),
        Dynamic(() =>
        {
            _ = ToolRevision;
            if (!PreviewElsewhere || previewSession?["renderer"] is not JsonNode renderer) return null;
            var rows = Column(Text(L("preview.elsewhere").Replace("%{device}", ToolString(renderer, "name"))).Wrap()).Padding(8).Gap(4);
            foreach (var tab in ToolItems(previewSession?["tabs"]))
            {
                string url = ToolString(tab, "url");
                if (url.Length > 0) rows.Add(SubtleButton(url, () => _ = OpenPreview(url)));
            }
            if (PreviewHost.previewOffered && Online) rows.Add(SubtleButton(L("preview.show_here"), () => ClaimPreview(true)));
            return rows;
        }), Show(() => { _ = ToolRevision; return Online && !PreviewElsewhere; }, () =>
        {
            var frame = Column(Dynamic(() => new PreviewViewport(this, SessionId).AlignSelf(Align.Stretch).Grow()).Grow())
                .AlignItems(Align.Stretch).Grow().Padding(1).Border(1, Design.Border).CornerRadius(10).Clip();
            int margin = OperatingSystem.IsAndroid() ? 0 : 8;
            return Column(frame).AlignItems(Align.Stretch).Grow().Padding(margin, margin, margin, margin);
        })
            .AlignSelf(Align.Stretch).Grow()).AlignItems(Align.Stretch).Background(Design.Paper).Grow();
    }

    private Node PreviewServers()
    {
        string thread = SessionId;
        if (thread.Length == 0) return Text(L("preview.no_dev_servers")).Padding(10);
        Subscribe("dev_servers", ToolSession(thread));
        Fuju.Scope.CurrentScope!.CancellationToken.Register(() =>
        {
            Unsubscribe("dev_servers", ToolSession(thread));
            devServers = null;
        });
        return Dynamic(() =>
        {
            _ = ToolRevision;
            var rows = Column(Text(L("preview.dev_servers")).FontSize(12).Color(Design.Muted))
                .AlignItems(Align.Stretch).Padding(10).Gap(5);
            if (devServers is not { Count: > 0 }) rows.Add(Text(L("preview.no_dev_servers")).FontSize(13).Color(Design.Muted));
            foreach (var server in ToolItems(devServers))
            {
                string port = ToolString(server, "port");
                string name = $"{ToolString(server, "process")} · {port}";
                if (server["cwd"] is JsonValue path) name += " · " + (path.ToString() is { Length: > 0 } cwd ? cwd : ".");
                rows.Add(SubtleButton(name, () =>
                {
                    ShowPreviewServers = false;
                    _ = OpenPreview($"http://localhost:{port}/");
                }));
            }
            return ScrollView(rows).MaxHeight(Math.Max(80, Math.Min(280, window.Size.Height / 3)));
        });
    }

    private async Task OpenPreview(string value)
    {
        if (PreviewElsewhere && PreviewHost.previewOffered && Online)
        {
            if (PreviewUri(value) is not { } target) return;
            pendingPreview = target.AbsoluteUri;
            ClaimPreview(true);
            return;
        }
        var page = previewViewport?.Page;
        if (page?.Surface == null)
        {
            if (IsLocalHost || OperatingSystem.IsBrowser()) await OpenExternal(value);
            else Error = L("preview.remote_isolation_unavailable");
            return;
        }
        try
        {
            page.Navigate(value);
            page.UserActed();
        }
        catch (Exception ex) { Error = ex.Message; }
    }

    internal static Uri? PreviewLocation(string value, bool external)
    {
        string address = value.Trim();
        if (address.Length == 0) return null;
        int scheme = address.IndexOf("://", StringComparison.Ordinal);
        if (ushort.TryParse(address, out ushort port))
        {
            if (port == 0) return null;
            address = $"http://localhost:{port}/";
        }
        else if (address.StartsWith("data:", StringComparison.OrdinalIgnoreCase) ||
            address.StartsWith("blob:", StringComparison.OrdinalIgnoreCase) ||
            address.Equals("about:blank", StringComparison.OrdinalIgnoreCase))
            return !external && Uri.TryCreate(address, UriKind.Absolute, out var document) ? document : null;
        else if (scheme <= 0 || !Uri.CheckSchemeName(address[..scheme]))
        {
            if (address.StartsWith("//", StringComparison.Ordinal)) address = address[2..];
            if (address.StartsWith('/') || address.Contains('\\')) return null;
            address = "http://" + address;
        }
        return Uri.TryCreate(address, UriKind.Absolute, out var uri) && uri.Scheme is "http" or "https" &&
            uri.UserInfo.Length == 0 && uri.Port != 0 ? uri : null;
    }

    private Uri? PreviewUri(string value, bool external = false)
    {
        if (PreviewLocation(value, external) is not { } uri)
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
        if (PreviewUri(value, external: true) is not { } uri)
            return;
        try
        {
            var target = await RoutePreview(uri);
            if (!await UriLauncher.Open(target))
                Error = L("preview.unavailable");
        }
        catch (Exception ex) { Error = ex.Message; }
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
