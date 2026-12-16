using System.Text.Json.Nodes;
using Fuju;

namespace Tcode;

public sealed partial class Workspace
{
    private readonly string previewClientId = Guid.NewGuid().ToString("N");
    private readonly Dictionary<string, JsonArray> previewTabs = [];
    private readonly Dictionary<string, PreviewPage> previewPages = [];
    private readonly Dictionary<ulong, CancellationTokenSource> previewCalls = [];
    private Workspace PreviewHost => paneOwner ?? this;
    private PreviewViewport? previewViewport;
    private bool previewOffered;
    private bool previewClaim;
    private string? pendingPreview;
    private bool PreviewEnabled => !OperatingSystem.IsBrowser() && (bool?)Settings?["browser"]?["enabled"] != false;
    private bool PreviewElsewhere => ToolString(previewSession?["renderer"], "id") is { Length: > 0 } id &&
        id != PreviewHost.previewClientId;

    private JsonObject PreviewClient() => new() { ["client"] = new JsonObject
        { ["id"] = previewClientId, ["name"] = Environment.MachineName, ["on_host"] = IsLocalHost } };

    private void OfferPreview()
    {
        bool offer = PreviewEnabled && !ViewOnly && ToolString(Scope, "type") == "full" &&
            window.NativeHandle != 0;
        if (offer == previewOffered) return;
        previewOffered = offer;
        if (offer) Subscribe("preview", PreviewClient());
        else
        {
            Unsubscribe("preview", PreviewClient());
            ReleasePreviews();
        }
    }

    private void ReleasePreviews()
    {
        foreach (var call in previewCalls.Values.ToArray())
        {
            call.Cancel();
            call.Dispose();
        }
        previewCalls.Clear();
        foreach (var page in previewPages.Values.ToArray()) page.Dispose();
        previewPages.Clear();
        previewTabs.Clear();
        foreach (var pane in PaneList) (pane.Id == 0 ? this : pane.View)?.ResetPreview();
    }

    private void ResetPreview()
    {
        previewSession = null;
        pendingPreview = null;
        previewClaim = false;
        PreviewAddress = "";
        ToolRevision++;
    }

    private Workspace? PreviewPane(string thread) => thread == SessionId ? this :
        PaneList.FirstOrDefault(p => p.Thread.SessionId == thread)?.View;

    private void RevealPreview(string thread)
    {
        if (PreviewPane(thread) is { toolsMounted: true } pane)
        {
            pane.OpenTool("preview");
            return;
        }
        if (!panels.TryGetValue(thread, out var state)) panels.Add(thread, state = new());
        state.Tab.Value = state.Selected.Value = ToolPage.Preview;
        state.Side.Value = true;
    }

    private void ClaimPreview(bool takeOver)
    {
        var host = PreviewHost;
        if (!host.previewOffered || !Online || SessionId.Length == 0 || previewClaim ||
            host.previewTabs.ContainsKey(SessionId) || PreviewElsewhere && !takeOver)
            return;
        previewClaim = true;
        Command("show_preview_here", new() { ["session_id"] = SessionId, ["client_id"] = host.previewClientId, ["take_over"] = takeOver });
    }

    private void PreviewSessionChanged(JsonNode item)
    {
        previewSession = item;
        if (PreviewElsewhere)
        {
            previewClaim = false;
            PreviewAddress = ToolString(ToolItems(item["tabs"]).FirstOrDefault(), "url");
        }
        else if (previewViewport is { } view && view.Thread == SessionId)
            view.Connect();
    }

    private void PreviewEvent(JsonNode? topic, string? type, JsonNode? item)
    {
        if (!previewOffered || item == null || ToolString(topic?["content"]?["client"], "id") != previewClientId) return;
        switch (type)
        {
            case "preview_rendering_replaced":
                var sessions = ToolItems(item).ToDictionary(s => ToolString(s, "session_id"));
                foreach (var id in previewTabs.Keys.Except(sessions.Keys).ToArray())
                {
                    previewTabs.Remove(id);
                    if (previewPages.Remove(id, out var page)) page.Dispose();
                    if (PreviewPane(id) is { } pane) pane.previewClaim = false;
                }
                foreach (var (thread, state) in sessions)
                {
                    if (!previewTabs.TryAdd(thread, (JsonArray?)state["tabs"]?.DeepClone() ?? [])) continue;
                    if (PreviewPane(thread) is not { } pane) continue;
                    pane.previewClaim = false;
                    if (pane.previewViewport is { } view && view.Thread == thread) view.Connect();
                }
                break;
            case "preview_request":
                _ = HandlePreviewRequest(item);
                break;
            case "preview_request_cancelled":
                if (item["request_id"] is JsonValue v && previewCalls.TryGetValue(v.GetValue<ulong>(), out var cancel))
                    cancel.Cancel();
                break;
        }
    }

    private PreviewPage PageForPreview(string thread)
    {
        if (previewPages.TryGetValue(thread, out var page)) return page;
        page = new PreviewPage(this, thread, previewTabs[thread]);
        previewPages.Add(thread, page);
        conversationScope!.Run(page.Start);
        return page;
    }

    private async Task HandlePreviewRequest(JsonNode item)
    {
        if (item["request_id"] is not JsonValue value) return;
        ulong id = value.GetValue<ulong>();
        var thread = ToolString(item, "session_id");
        if (previewCalls.ContainsKey(id)) return;
        CancellationTokenSource? cancel = null;
        JsonObject reply;
        try
        {
            if (!PreviewEnabled || !previewTabs.ContainsKey(thread))
                throw new InvalidOperationException(L("browser.disabled_error"));
            var request = item["request"];
            string name = request is JsonObject op ? op.First().Key : request?.ToString() ?? "";
            var args = request is JsonObject obj ? obj[name]?.DeepClone() as JsonObject ?? new() : new JsonObject();
            if (name is "Open" or "Navigate" or "Resize") RevealPreview(thread);
            var page = PageForPreview(thread);
            cancel = CancellationTokenSource.CreateLinkedTokenSource(page.Closed);
            previewCalls.Add(id, cancel);
            reply = new() { ["Ok"] = await page.Invoke(name, args, cancel.Token) };
        }
        catch (Exception e)
        {
            reply = new() { ["Err"] = e.Message };
        }
        if (cancel != null)
        {
            if (previewCalls.GetValueOrDefault(id) != cancel) return;
            previewCalls.Remove(id);
            bool stopped = cancel.IsCancellationRequested;
            cancel.Dispose();
            if (stopped) return;
        }
        Command("preview_reply", new() { ["request_id"] = id, ["response"] = reply });
    }
}
