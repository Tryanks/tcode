using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private enum ToolPage { Terminal, Changes, PullRequests, Preview }

    [State] public partial int SelectedTool { get; set; }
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
            return Column(
                Wrap(
                    Switch("terminal.title", ToolPage.Terminal),
                    Switch("chat.rail_changes", ToolPage.Changes),
                    Switch("pull_requests.title", ToolPage.PullRequests),
                    Switch("preview.title", ToolPage.Preview)).Gap(4),
                Dynamic(() => (ToolPage)workspace.SelectedTool switch
                {
                    ToolPage.Changes => ScrollView(workspace.GitView()).Grow(),
                    ToolPage.PullRequests => ScrollView(workspace.PullRequestsView()).Grow(),
                    ToolPage.Preview => workspace.PreviewView(),
                    _ => workspace.TerminalView(),
                }).Grow()).AlignItems(Align.Stretch).Gap(8);
        }

        private Node Switch(string key, ToolPage page) =>
            Button(workspace.L(key), () => workspace.SelectedTool = (int)page);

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
        subscribedToolTopics.Add("git_status");
        if (ToolAllowed("preview"))
            subscribedToolTopics.Add("preview_session");
        if (Scope?["type"]?.ToString() == "full")
            subscribedToolTopics.Add("dev_servers");
        foreach (var topic in subscribedToolTopics)
            Subscribe(topic, ToolSession(thread));
        UpdateTerminalSubscriptions(SessionStatus);
    }

    private void DisconnectTools()
    {
        foreach (var id in terminalFrames.Keys)
            Unsubscribe("terminal", new() { ["terminal_id"] = id });
        terminalFrames.Clear();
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
        previewRoutes.Clear();
        PreviewAddress = "";
        ClearGit();
        ClearPullRequests();
        ToolRevision++;
    }

    private void OnToolsEvent(JsonNode envelope)
    {
        if (!toolsMounted || SessionId.Length == 0)
            return;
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
            case "git_status_replaced":
                gitStatus = item;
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

    private readonly Dictionary<string, Uri> previewRoutes = new(StringComparer.OrdinalIgnoreCase);
    private IPreviewSurface? previewSurface;
    private void SetPreviewReady(bool ready) => PreviewReady = ready;
    [State] public partial bool PreviewReady { get; set; }
    [State] public partial string PreviewAddress { get; set; } = "";

    private Node PreviewView() => Show(() =>
    {
        _ = Revision;
        return PreviewEnabled && ToolAllowed("preview");
    }, BuildPreview, () => Text(L("browser.disabled_panel")).Wrap());

    private Node BuildPreview() =>
        Column(
            TextField(() => PreviewAddress, value => PreviewAddress = value)
                .Header(L("preview.title")).Placeholder(L("preview.url_placeholder")),
            Wrap(
                Button(L("preview.back"), () => previewSurface?.Back()).Enabled(() => PreviewReady),
                Button(L("preview.forward"), () => previewSurface?.Forward()).Enabled(() => PreviewReady),
                Button(L("preview.stop"), () => previewSurface?.Stop()).Enabled(() => PreviewReady),
                Button(L("preview.reload"), () => previewSurface?.Reload()).Enabled(() => PreviewReady),
                Button(L("preview.title"), () => OpenPreview(PreviewAddress)).Enabled(() => PreviewReady && PreviewAddress.Length > 0),
                Button(L("preview.open_external"), () => OpenExternal(PreviewAddress)).Enabled(() => PreviewAddress.Trim().Length > 0)
            ).Gap(4),
            Dynamic(() =>
            {
                _ = ToolRevision;
                var rows = Column().Gap(6);
                if (previewSession?["renderer"] is JsonNode renderer && ToolString(renderer, "id") != previewClientId)
                {
                    rows.Add(Text(L("preview.elsewhere").Replace("%{device}", ToolString(renderer, "name"))));
                    if (previewSurface is IPreviewScript && !ViewOnly)
                        rows.Add(Button(L("preview.show_here"), () => ClaimPreview(true)));
                }
                foreach (var tab in ToolItems(previewSession?["tabs"]))
                {
                    string url = ToolString(tab, "url");
                    if (url.Length > 0)
                        rows.Add(Button(url, () => OpenPreview(url)));
                }
                rows.Add(Text(L("preview.dev_servers")));
                if (devServers is { Count: 0 })
                    rows.Add(Text(L("preview.no_dev_servers")));
                foreach (var server in ToolItems(devServers))
                {
                    string port = ToolString(server, "port");
                    rows.Add(Button($"{ToolString(server, "process")} · {port}",
                        () => OpenPreview($"http://localhost:{port}/")).Enabled(!OperatingSystem.IsBrowser()));
                }
                return rows;
            }), new PreviewViewport(this).AlignSelf(Align.Stretch).Grow()).AlignItems(Align.Stretch).Gap(8).Grow();

    private async Task OpenPreview(string value)
    {
        var surface = previewSurface;
        if (surface == null)
        {
            await OpenExternal(value);
            return;
        }
        try
        {
            await NavigatePreview(surface, value);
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

    private async Task NavigatePreview(IPreviewSurface surface, string value)
    {
        if (PreviewUri(value) is not { } uri)
            throw new InvalidOperationException(Error);
        var routed = await RoutePreview(uri);
        if (surface != previewSurface)
            return;
        PreviewAddress = uri.AbsoluteUri;
        surface.Navigate(routed);
    }

    private async Task<string> RoutePreview(Uri uri)
    {
        if (!uri.IsLoopback || IsLocalHost)
            return uri.AbsoluteUri;
        if (!ToolAllowed("preview") || connection == null)
            throw new InvalidOperationException(L("preview.external_unavailable"));
        string url = await connection.RoutePreviewAsync(uri.AbsoluteUri);
        var local = new Uri(url);
        if (local != uri)
            previewRoutes[local.GetLeftPart(UriPartial.Authority)] = uri;
        return url;
    }

    private string OriginalPreviewAddress(string url)
    {
        if (Uri.TryCreate(url, UriKind.Absolute, out var uri) &&
            previewRoutes.TryGetValue(uri.GetLeftPart(UriPartial.Authority), out var host))
            return new Uri(new Uri(host.GetLeftPart(UriPartial.Authority)), uri.PathAndQuery + uri.Fragment).AbsoluteUri;
        return url;
    }
}
