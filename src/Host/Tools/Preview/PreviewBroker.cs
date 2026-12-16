using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed class PreviewBroker : IDisposable
{
    private sealed class Renderer(string connection, string id, string name, bool onHost)
    {
        public string Connection => connection;
        public string Id => id;
        public string Name = name;
        public bool OnHost => onHost;
        public long Seen;

        public bool Matches(HostCall c) => c.Peer.Id == connection && Text(c.Args["client"]?["id"]) == id;

        public JsonObject ToJson() => new() { ["id"] = id, ["name"] = Name, ["on_host"] = onHost };
    }

    private sealed class Page(string thread)
    {
        public string Thread => thread;
        public Renderer? Renderer;
        public JsonArray Tabs = [];
        public long Input;
        public long Observed;

        public JsonObject ToJson()
        {
            var data = new JsonObject { ["session_id"] = thread };
            if (Renderer is not null) data["renderer"] = Renderer.ToJson();
            if (Tabs.Count > 0) data["tabs"] = Tabs.DeepClone();
            if (Input != Observed) data["user_acted_since_snapshot"] = true;
            return data;
        }
    }

    private sealed record Request(long Id, Page Page, Renderer Renderer, string Operation, long Input)
    {
        public readonly TaskCompletionSource<JsonObject> Completion =
            new(TaskCreationOptions.RunContinuationsAsynchronously);
    }

    private readonly HostRuntime host;
    private readonly Dictionary<string, Page> pages = [];
    private readonly Dictionary<string, Renderer> renderers = [];
    private readonly Dictionary<long, Request> pending = [];

    public PreviewBroker(HostRuntime host)
    {
        this.host = host;
        host.Command("show_preview_here", ShowHere);
        host.Command("report_preview_tabs", ReportTabs);
        host.Command("report_preview_input", ReportInput);
        host.Command("preview_reply", Reply);
        host.Topic("preview", Subscribe);
        host.Topic("preview_session", call => SessionSnapshot(Session(call.SessionId)));
        host.Unsubscribed += Unsubscribe;
        host.Disconnected += Disconnect;
        host.SettingsChanged += SettingsChanged;
        host.Authorizing += Authorize;
    }

    private bool Enabled => Flag(host.Settings["browser"]?["enabled"], true);
    private bool CanEvaluate => Flag(host.Settings["browser"]?["allow_evaluate"], true);

    private void Authorize(HostCall call, string kind)
    {
        if (call.Type is "preview" or "preview_reply" or "show_preview_here" or "report_preview_tabs" or "report_preview_input")
        {
            if (!call.Peer.Full) throw new ProtocolException("out_of_scope", "A full-access client must render the preview.");
        }
        else if (call.Type == "preview_session" && call.Peer.SpaceId is not null)
            throw new ProtocolException("out_of_scope", "This space cannot inspect preview sessions.");
    }

    private Page Session(string id)
    {
        host.Session(id);
        if (!pages.TryGetValue(id, out var page)) pages.Add(id, page = new(id));
        return page;
    }

    private static ProtocolException Unavailable(string detail) => new("preview_unavailable", detail);

    private JsonObject Subscribe(HostCall call)
    {
        var client = call.Args["client"]?.AsObject() ?? throw Unavailable("A preview client is required.");
        var id = client.Required("id");
        var name = client.Required("name");
        if (renderers.TryGetValue(id, out var renderer))
        {
            if (renderer.Connection != call.Peer.Id) throw Unavailable("This preview client is already connected.");
            if (renderer.Name != name)
            {
                renderer.Name = name;
                foreach (var page in pages.Values.Where(p => p.Renderer == renderer).ToArray()) Notify(page);
            }
        }
        else
        {
            renderer = new Renderer(call.Peer.Id, id, name, call.Peer.IsLocal && Flag(client["on_host"]));
            renderers.Add(id, renderer);
        }
        renderer.Seen = host.NextOperationId();
        return Rendering(renderer);
    }

    private JsonObject Rendering(Renderer renderer) => Wire.Tag("preview_rendering_replaced",
        List(pages.Values.Where(page => page.Renderer == renderer).Select(page => page.ToJson())));

    private static JsonObject SessionSnapshot(Page page) => Wire.Tag("preview_session_replaced", page.ToJson());

    private void Notify(Page page) =>
        host.Publish("preview_session", SessionSnapshot(page), sub => sub.SessionId == page.Thread);

    private void Release(Renderer renderer)
    {
        renderers.Remove(renderer.Id);
        foreach (var page in pages.Values.Where(p => p.Renderer == renderer).ToArray())
            Transfer(page, null, $"The preview on {renderer.Name} disconnected. The next call can use another client.");
    }

    private void Unsubscribe(HostCall call)
    {
        if (call.Type != "preview" || Text(call.Args["client"]?["id"]) is not string id ||
            !renderers.TryGetValue(id, out var renderer) || !renderer.Matches(call) ||
            host.Subscribers("preview").Any(renderer.Matches)) return;
        Release(renderer);
    }

    private void Disconnect(HostPeer peer)
    {
        foreach (var renderer in renderers.Values.Where(r => r.Connection == peer.Id).ToArray()) Release(renderer);
    }

    private void Transfer(Page page, Renderer? renderer, string reason)
    {
        var prior = page.Renderer;
        if (prior == renderer) return;
        page.Renderer = renderer;
        if (prior is not null)
        {
            Cancel(page.Thread, reason);
            host.Publish("preview", Rendering(prior), prior.Matches);
        }
        if (renderer is not null) host.Publish("preview", Rendering(renderer), renderer.Matches);
        Notify(page);
    }

    private Renderer Client(HostCall call)
    {
        if (!renderers.TryGetValue(call.Args.Required("client_id"), out var renderer) ||
            renderer.Connection != call.Peer.Id) throw Unavailable("This connection has no such preview browser.");
        return renderer;
    }

    private JsonObject ShowHere(HostCall call)
    {
        var renderer = Client(call);
        var page = Session(call.SessionId);
        renderer.Seen = host.NextOperationId();
        if (page.Renderer is null || Flag(call.Args["take_over"]))
            Transfer(page, renderer, $"The preview moved to {renderer.Name}. Take a fresh snapshot there.");
        return Wire.Unit();
    }

    private JsonObject ReportTabs(HostCall call)
    {
        var page = Session(call.SessionId);
        if (Client(call) != page.Renderer) return Wire.Unit();
        if (call.Args["tabs"] is not JsonArray tabs)
            throw new ProtocolException("decode_error", "Preview tabs must form a list.");
        var normalized = new JsonArray();
        foreach (var item in tabs)
        {
            if (item is not JsonObject tab) throw new ProtocolException("decode_error", "Invalid preview tab.");
            var current = new JsonObject();
            if (Text(tab["url"]) is string url) current["url"] = url;
            if (tab["canvas"] is not null)
            {
                if (tab["canvas"] is not JsonArray { Count: 2 } canvas ||
                    Number(canvas[0]) is <= 0 or > int.MaxValue || Number(canvas[1]) is <= 0 or > int.MaxValue)
                    throw new ProtocolException("decode_error", "Invalid canvas dimensions.");
                current["canvas"] = new JsonArray(Number(canvas[0]), Number(canvas[1]));
            }
            normalized.Add(current);
        }
        if (!JsonNode.DeepEquals(page.Tabs, normalized))
        {
            page.Tabs = normalized;
            Notify(page);
        }
        return Wire.Unit();
    }

    private JsonObject ReportInput(HostCall call)
    {
        var page = Session(call.SessionId);
        if (Client(call) != page.Renderer) return Wire.Unit();
        var alreadyReported = page.Input != page.Observed;
        page.Input++;
        if (!alreadyReported) Notify(page);
        return Wire.Unit();
    }

    private JsonObject Reply(HostCall call)
    {
        var id = Number(call.Args["request_id"]);
        if (!pending.TryGetValue(id, out var request)) return Wire.Unit();
        if (request.Renderer.Connection != call.Peer.Id || request.Page.Renderer != request.Renderer)
            throw new ProtocolException("out_of_scope", "Only the current preview renderer can answer.");
        if (call.Args["response"] is not JsonObject response)
            throw new ProtocolException("decode_error", "Missing preview response.");
        if (Text(response["Err"]) is string error)
        {
            pending.Remove(id);
            request.Completion.TrySetException(new ProtocolException("preview_failed", error));
            return Wire.Unit();
        }
        if (response["Ok"] is not JsonObject { Count: 1 } value ||
            (!value.ContainsKey("Json") && value["Image"] is not JsonObject))
            throw new ProtocolException("decode_error", "Invalid preview result.");
        pending.Remove(id);
        var result = (JsonObject)value.DeepClone();
        var page = request.Page;
        if (request.Operation == "preview_status" && result["Json"] is JsonObject status)
        {
            status["renderedOn"] = request.Renderer.Name;
            status["userActedSinceSnapshot"] = page.Input != page.Observed;
        }
        if (request.Operation == "preview_snapshot" && request.Input > page.Observed)
        {
            page.Observed = request.Input;
            if (page.Observed == page.Input) Notify(page);
        }
        request.Completion.TrySetResult(result);
        return Wire.Unit();
    }

    public async Task<JsonObject> InvokeAsync(SessionState caller, string tool, JsonObject args, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        var peer = host.CallerPeer(caller);
        if (!Enabled || peer.SpaceId is not null && !Flag(peer.Policy?["preview"]))
            throw Unavailable("Preview is turned off for this thread.");
        if (tool == "preview_evaluate" && !CanEvaluate)
            throw Unavailable("JavaScript evaluation is turned off in Browser settings.");
        var op = PreviewRequests.Build(tool, args);
        var page = Session(caller.Id);
        if (page.Renderer is null)
        {
            var selected = renderers.Values.Where(r => host.Subscribers("preview").Any(r.Matches))
                .MaxBy(r => (r.OnHost, r.Seen)) ??
                throw Unavailable("No connected client has a preview browser.");
            Transfer(page, selected, "");
        }
        var renderer = page.Renderer!;
        var id = host.NextOperationId();
        var request = new Request(id, page, renderer, tool, page.Input);
        pending.Add(id, request);
        try
        {
            host.Publish("preview", Wire.Tag("preview_request", new JsonObject
            {
                ["session_id"] = page.Thread, ["request_id"] = id, ["request"] = op
            }), renderer.Matches);
            return await request.Completion.Task.WaitAsync(cancel);
        }
        finally
        {
            if (pending.Remove(id)) SendCancellation(request);
        }
    }

    private void SendCancellation(Request request) =>
        host.Publish("preview", Wire.Tag("preview_request_cancelled", new JsonObject { ["request_id"] = request.Id }),
            request.Renderer.Matches);

    private void Fail(Request request, string detail)
    {
        pending.Remove(request.Id);
        SendCancellation(request);
        request.Completion.TrySetException(Unavailable(detail));
    }

    public void Cancel(string sessionId, string detail = "Preview operation cancelled.")
    {
        foreach (var request in pending.Values.Where(p => p.Page.Thread == sessionId).ToArray()) Fail(request, detail);
    }

    public void Remove(string sessionId)
    {
        Cancel(sessionId);
        if (pages.Remove(sessionId, out var page) && page.Renderer is { } renderer)
            host.Publish("preview", Rendering(renderer), renderer.Matches);
    }

    private void SettingsChanged()
    {
        foreach (var request in pending.Values.ToArray())
            if (!Enabled || !CanEvaluate && request.Operation == "preview_evaluate")
                Fail(request, "Browser settings changed while this operation was pending.");
    }

    public void Dispose()
    {
        host.Unsubscribed -= Unsubscribe;
        host.Disconnected -= Disconnect;
        host.SettingsChanged -= SettingsChanged;
        host.Authorizing -= Authorize;
        foreach (var request in pending.Values.ToArray()) Fail(request, "The host is closing.");
        renderers.Clear();
        pages.Clear();
    }
}
