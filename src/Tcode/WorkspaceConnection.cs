using System.Diagnostics;
using System.Text.Json.Nodes;
using Fuju;

namespace Tcode;

public sealed partial class Workspace
{
    private readonly Connection.Delivery ownedDelivery = new();
    private Connection.Delivery delivery => paneOwner?.delivery ?? ownedDelivery;
    private Connection? ownedConnection;
    private Connection? connection => paneOwner?.connection ?? ownedConnection;
    private readonly PaneSubscriptions subscriptions = new();
    private int failures;
    private long connectedAt;
    private bool reconnectScheduled;
    internal Action? ReloadMachines { get; init; }
    internal Connection.Pairing? PendingPair { get; init; }

    private bool parked;
    private bool Current(Connection current) => !parked && connection == current && !Unmounted.IsCancellationRequested;

    private async Task Connect()
    {
        if (parked || Unmounted.IsCancellationRequested) return;
        var old = connection;
        var current = new Connection(delivery)
        {
            PendingPair = PendingPair,
            MachinesChanged = () => window.Post(() =>
            {
                if (!Unmounted.IsCancellationRequested) ReloadMachines?.Invoke();
            }),
            RouteChanged = (source, route) => window.Post(() =>
            {
                if (Current(source)) ActiveRoute = route;
            })
        };
        ActiveRoute = null;
#if !IOS && !ANDROID && !TCODE_BROWSER
        if (IsLocalHost)
        {
            MigrationState = "";
            current.StartupChanged = status => window.Post(() => { if (Current(current)) UpdateMigration(status); });
        }
#endif
        if (old != null) ReleasePreviews();
        ownedConnection = current;
        Online = false;
        InvalidatePermissions();
        ClearRuntimeCards();
        Error = OperatingSystem.IsBrowser() && old != null ? L("remote.state.reconnecting") : "";
        reconnectScheduled = false;
        connectedAt = 0;
        bool restore = old != null && Scope != null;
        try
        {
            if (old != null) await old.DisposeAsync().ConfigureAwait(false);
            if (!Current(current))
            {
                await current.DisposeAsync().ConfigureAwait(false);
                return;
            }
            await current.StartAsync(hostId.Length > 0 ? hostId : null,
                envelope => window.Post(() =>
                {
                    if (!Current(current)) return;
                    if (restore && (string?)envelope["event"]?["type"] == "scope_snapshot")
                    {
                        restore = false;
                        var scope = envelope["event"]?["content"];
                        if (!replica.SameScope(scope))
                        {
                            subscriptions.Clear();
                        }
                        Receive(envelope, restoring: true);
                        foreach (var (type, fields) in subscriptions.Watched())
                            _ = Request("subscribe", type, fields,
                                type == "session_events" ? PaneCursor((string?)fields?["session_id"]) : null);
                        MobileDiagnostics.Record("restored-scope");
                    }
                    else Receive(envelope);
                }),
                error => window.Post(() => Disconnected(current, error)),
                error => window.Post(() => { if (Current(current)) Error = error; }),
                online => window.Post(() =>
                {
                    if (!Current(current)) return;
                    ShowAvailability(current, online);
                    if (!online) InvalidatePermissions();
                    else if (Page == "settings" && SettingsSection == "settings.computer_use") _ = ReadComputerPermissions();
                })).ConfigureAwait(false);
            window.Post(() =>
            {
                if (!Current(current) || current.Closed) return;
                ShowAvailability(current, current.Available);
                connectedAt = Stopwatch.GetTimestamp();
                Subscribe("scope");
            });
        }
        catch (OperationCanceledException) when (Unmounted.IsCancellationRequested || current.Closed) { }
        catch (Exception error)
        {
            MobileDiagnostics.Record("disconnected", error);
            window.Post(() => Disconnected(current, error.Message, error is TimeoutException));
        }
    }

    private void ShowAvailability(Connection current, bool online)
    {
        if (!Current(current)) return;
        Online = online;
        if (!online) ReleasePreviews();
        if (online)
        {
            MachineFailure = null;
            ResumeFileSelection();
            foreach (var pane in PaneList.Where(p => p.Id != 0)) pane.View?.ResumeFileSelection();
        }
        var reconnecting = L("remote.state.reconnecting");
        if (!online && Error.Length == 0) Error = reconnecting;
        else if (online && Error == reconnecting) Error = "";
    }

    private void Disconnected(Connection current, string error, bool timedOut = false)
    {
        if (!Current(current)) return;
        Online = false;
        ReleasePreviews();
        ClearRuntimeCards();
        if (OperatingSystem.IsBrowser())
        {
            Error = L(current.CanRetry ? "remote.state.reconnecting" : "remote.failure.protocol_mismatch");
        }
        else if (HostId.Length > 0)
        {
            MachineFailure = timedOut ? "timeout" : MachineConnection.Failure(error);
            Error = L("remote.failure." + MachineFailure);
        }
        else Error = error;
        if (reconnectScheduled || !current.CanRetry || IsLocalHost) return;
        reconnectScheduled = true;
        if (connectedAt != 0 && Stopwatch.GetElapsedTime(connectedAt) >= TimeSpan.FromSeconds(30)) failures = 0;
        int seconds = Math.Min(30, 1 << Math.Min(failures, 5));
        failures = Math.Min(5, failures + 1);
        _ = RetryAfter(current, TimeSpan.FromSeconds(seconds * (0.8 + Random.Shared.NextDouble() * 0.4)));
    }

    private async Task RetryAfter(Connection current, TimeSpan delay)
    {
        try { await Task.Delay(delay, Unmounted).ConfigureAwait(false); }
        catch (OperationCanceledException) { return; }
        window.Post(() => { if (Current(current) && !Online) _ = Connect(); });
    }

    private async Task<JsonNode?> Request(string kind, string type, JsonNode? content, long? after = null,
        Action<string>? onError = null)
    {
        var current = connection;
        try
        {
            if (kind == "command") return await DispatchCommand(current, type, content).ConfigureAwait(false);
            if (current == null || current.Closed) return null;
            if (!Online && kind == "query") return null;
            var fingerprint = kind == "subscribe" && type is "index" or "space_index" ? Common.KnownIndex : null;
            return await current.RequestAsync(kind, type, content, Unmounted, after, fingerprint).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (Unmounted.IsCancellationRequested || current?.Closed == true) { return null; }
        catch (Connection.Rejected error) when (kind == "subscribe" && current != null &&
            error.Code is "unknown_session" or "session_not_found" && (string?)content?["session_id"] is { } missing)
        {
            window.Post(() =>
            {
                if (Current(current)) RetireMissingThread(missing);
            });
            return null;
        }
        catch (Exception error)
        {
            if (onError != null) onError(error.Message);
            else window.Post(() =>
            {
                if (current == null ? Unmounted.IsCancellationRequested : !Current(current)) return;
                if (type == "run_git_action" && (paneOwner ?? this).runtimeCards.Values.Any(card => card.Details == error.Message))
                    return;
                Error = error.Message;
            });
            return null;
        }
    }

    private Task<JsonNode?> DispatchCommand(Connection? current, string type, JsonNode? content)
    {
        if (current != connection) return Task.FromResult<JsonNode?>(null);
        return delivery.Send(hostId, type, content, Unmounted);
    }

    private Task<JsonNode?> Query(string type, JsonObject? content = null) => Request("query", type, content);
    internal Task<JsonNode?> SendCommand(string type, JsonObject? content = null) => Request("command", type, content);
    private void Command(string type, JsonObject? content = null) => _ = SendCommand(type, content);
    private void Subscribe(string type, JsonObject? content = null)
    {
        Workspace owner = paneOwner ?? this;
        if (type is not ("scope" or "index" or "space_index" or "settings" or "providers" or "hosting" or "browser_access" or "runtime_events")
            && !owner.subscriptions.Start(this, type, content)) return;
        _ = owner.Request("subscribe", type, content);
    }

    private void Unsubscribe(string type, JsonObject? content = null)
    {
        Workspace owner = paneOwner ?? this;
        if (owner.subscriptions.Stop(this, type, content)) _ = owner.Request("unsubscribe", type, content);
    }

    private static JsonObject SessionFields(string id) => new() { ["session_id"] = id };
}
