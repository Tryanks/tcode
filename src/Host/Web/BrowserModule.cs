using System.Net;
using System.Text.Json.Nodes;

namespace Tcode.Host.Web;

internal sealed class BrowserModule(BrowserOptions? options, bool? enabled) : IHostModule, IAsyncDisposable
{
    private HostRuntime host = null!;
    private BrowserServer? server;
    private BrowserAccounts? accounts;
    private readonly SemaphoreSlim configuring = new(1);
    private string? problem;

    private BrowserAccounts Accounts
    {
        get
        {
            if (accounts != null) return accounts;
            accounts = new BrowserAccounts(host.DataDirectory, (string?)host.Settings["remote_host_name"] ?? Environment.MachineName);
            accounts.Changed += Notify;
            return accounts;
        }
    }

    public void Register(HostRuntime runtime)
    {
        host = runtime;
        host.Topic("browser_access", Status);
        host.Query("browser_access", Status);
        host.Command("configure_browser", ConfigureAsync);
    }

    private void Notify() => host.Post(() => host.Invalidate("browser_access"));

    internal async Task StartAsync(CancellationToken cancel)
    {
        if (!(enabled ?? (bool?)host.Extras["browser_access_enabled"] == true)) return;
        try { await ListenAsync(cancel); }
        catch (Exception error) when (enabled == null && !cancel.IsCancellationRequested)
        {
            problem = error.Message;
            Console.Error.WriteLine("Browser access: " + problem);
        }
    }

    private async Task ListenAsync(CancellationToken cancel, BrowserOptions? requested = null)
    {
        if (server != null)
        {
            if (requested != null && server.Options != requested)
                throw new ProtocolException("invalid_state", "Browser access is already running with different settings. Stop it on this computer before changing the listener.");
            return;
        }
        var listener = new BrowserServer(host, Accounts, requested ?? options ?? BrowserOptions.Local);
        try
        {
            await listener.StartAsync(cancel);
            server = listener;
            problem = null;
        }
        catch { await listener.DisposeAsync(); throw; }
    }

    private static void RequireOwner(HostCall call)
    {
        if (!call.Peer.IsLocal) throw new ProtocolException("out_of_scope", "Manage browser access on the host computer.");
    }

    private JsonObject Status(HostCall call)
    {
        RequireOwner(call);
        return Wire.Tag("browser_access_replaced", new JsonObject
        {
            ["enabled"] = server != null, ["configured"] = Accounts.Configured,
            ["address"] = server?.Address?.AbsoluteUri, ["fingerprint"] = server?.Fingerprint, ["error"] = problem,
            ["devices"] = Accounts.List()
        });
    }

    private async Task<JsonObject> ConfigureAsync(HostCall call)
    {
        RequireOwner(call);
        await configuring.WaitAsync(call.Cancel);
        try
        {
            switch (call.Args.Required("action"))
            {
                case "start_once":
                    BrowserOptions? requested = null;
                    if ((string?)call.Args["listen"] is { } address)
                    {
                        var name = (string?)call.Args["name"];
                        if (!IPEndPoint.TryParse(address, out var listen) ||
                            name != null && Uri.CheckHostName(name) == UriHostNameType.Unknown)
                            throw new ProtocolException("decode_error", "Invalid browser address.");
                        requested = (options ?? BrowserOptions.Local) with
                        {
                            Listen = listen, PublicName = name, Certificate = (string?)call.Args["certificate"],
                            Key = (string?)call.Args["key"]
                        };
                    }
                    await ListenAsync(call.Cancel, requested);
                    host.Invalidate("browser_access");
                    return Status(call);
                case "enable":
                    await ListenAsync(call.Cancel);
                    host.Extras["browser_access_enabled"] = true;
                    break;
                case "disable":
                    await StopAsync();
                    host.Extras.Remove("browser_access_enabled");
                    problem = null;
                    break;
                case "set_password":
                    await Accounts.SetPasswordAsync(call.Args.Required("password"), (bool?)call.Args["revoke"] ?? true, call.Cancel);
                    break;
                case "revoke":
                    Accounts.Revoke(call.Args.Required("id"));
                    break;
                default: throw new ProtocolException("decode_error", "Unknown browser access action.");
            }
            host.Changed();
            await host.FlushAsync(call.Cancel);
            host.Invalidate("browser_access");
            return Status(call);
        }
        finally { configuring.Release(); }
    }

    private async Task StopAsync()
    {
        if (server is not { } listener) return;
        server = null;
        await listener.DisposeAsync();
    }

    public async ValueTask DisposeAsync()
    {
        if (accounts != null) accounts.Changed -= Notify;
        await StopAsync();
        configuring.Dispose();
    }
}
