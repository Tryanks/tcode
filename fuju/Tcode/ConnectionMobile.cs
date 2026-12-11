#if IOS || ANDROID
using System.Runtime.InteropServices;
using System.Text.Json.Nodes;

namespace Tcode;

internal sealed partial class Connection
{
#if IOS
    private const string Bridge = "__Internal";
    private const string Platform = "iOS";
    private static string DataDirectory => System.IO.Path.Combine(
        Foundation.NSFileManager.DefaultManager.GetUrls(Foundation.NSSearchPathDirectory.ApplicationSupportDirectory,
            Foundation.NSSearchPathDomain.User)[0].Path!, "tcode");
    private static string DeviceName => UIKit.UIDevice.CurrentDevice.Name;
#else
    private const string Bridge = "tcode_fuju_mobile";
    private const string Platform = "Android";
    private static string DataDirectory => Android.App.Application.Context.FilesDir!.AbsolutePath;
    private static string DeviceName => Android.OS.Build.Model ?? Platform;
#endif

    internal static string DeviceDataDirectory => DataDirectory;

    private ulong attachment;
    internal void RememberApplied(string session, long after)
    {
        if (attachment == 0 || Closed) return;
        try { Call("cursor", attachment, new JsonObject { ["session"] = session, ["after"] = after }.ToJsonString()); }
        catch (IOException) when (Closed) { }
    }

    [LibraryImport(Bridge, EntryPoint = "tcode_mobile_call", StringMarshalling = StringMarshalling.Utf8)]
    private static partial IntPtr MobileCall(string operation, string? directory, string? name,
        string? platform, ulong attachment, string? argument);

    [LibraryImport(Bridge, EntryPoint = "tcode_mobile_free")]
    private static partial void MobileFree(IntPtr value);

    private static JsonNode? Call(string operation, ulong handle = 0, string? argument = null)
    {
#if ANDROID
        if (operation is "pair" or "connect") MobileDiscovery.Install();
#endif
        var setup = operation is "connect" or "list" or "pair" or "forget";
        var value = MobileCall(operation, setup ? DataDirectory : null, setup ? DeviceName : null,
            setup ? Platform : null, handle, argument);
        try
        {
            var reply = JsonNode.Parse(Marshal.PtrToStringUTF8(value) ?? throw new IOException("Native connection failed."));
            if (reply?["Err"] is {} error) throw new IOException(error.ToString());
            return reply?["Ok"];
        }
        finally
        {
            MobileFree(value);
        }
    }

    private async Task OpenAsync(string? hostId, CancellationToken cancel)
    {
#if ANDROID
        await MobileDiscovery.RequestLocalNetwork().WaitAsync(cancel);
#endif
        try
        {
            attachment = await Task.Run(() => (ulong)(Call("connect", argument: hostId)
                ?? throw new IOException("Missing connection handle.")), cancel);
        }
        catch (IOException error) when (error.Message == "No paired machine selected.")
        {
            CanRetry = false;
            throw;
        }
    }

    private async Task<string?> ReadAsync(CancellationToken cancel)
        {
        try { return await Task.Run(() => Call("read", attachment)?.ToJsonString(), cancel); }
        catch (IOException error) when (error.Message is "AuthenticationRejected" or "ProtocolMismatch" or "AccessClosed")
        {
            CanRetry = false;
            throw;
        }
    }

    private async Task WriteAsync(string line, CancellationToken cancel)
        => await Task.Run(() => Call("write", attachment, line), cancel);

    private Task CloseAsync()
    {
        if (attachment != 0) Call("close", attachment);
        return Task.CompletedTask;
    }

    internal static async Task<string> PairAsync(string invitation, string? address = null)
    {
#if ANDROID
        var authorized = await MobileDiscovery.RequestLocalNetwork();
        if (!authorized && (address != null || invitation.Contains("traverse=off", StringComparison.OrdinalIgnoreCase)))
            throw new IOException("local_network_denied");
#endif
        return await Task.Run(() => (string?)Call("pair", argument: new JsonObject
            { ["invite"] = invitation, ["address"] = address }.ToJsonString()) ?? throw new IOException("Missing machine ID."));
    }

    internal static Task<JsonArray> ListHostsAsync()
        => Task.Run(() => Call("list")!.AsArray());

    internal static Task ForgetAsync(string id)
        => Task.Run(() => Call("forget", argument: id));
}
#endif
