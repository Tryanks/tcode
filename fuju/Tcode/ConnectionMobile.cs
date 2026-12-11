#if IOS || ANDROID
using System.Runtime.InteropServices;
using System.Text.Json.Nodes;

namespace Tcode;

internal sealed partial class Connection
{
#if IOS
    private const string Bridge = "__Internal";
    private const string Platform = "iOS";
    private static string DataDirectory => Path.Combine(
        Foundation.NSFileManager.DefaultManager.GetUrls(Foundation.NSSearchPathDirectory.ApplicationSupportDirectory,
            Foundation.NSSearchPathDomain.User)[0].Path!, "tcode");
    private static string DeviceName => UIKit.UIDevice.CurrentDevice.Name;
#else
    private const string Bridge = "tcode_fuju_mobile";
    private const string Platform = "Android";
    private static string DataDirectory => Android.App.Application.Context.FilesDir!.AbsolutePath;
    private static string DeviceName => Android.OS.Build.Model ?? Platform;
#endif

    private ulong attachment;

    [LibraryImport(Bridge, EntryPoint = "tcode_mobile_call", StringMarshalling = StringMarshalling.Utf8)]
    private static partial IntPtr MobileCall(string operation, string? directory, string? name,
        string? platform, ulong attachment, string? argument);

    [LibraryImport(Bridge, EntryPoint = "tcode_mobile_free")]
    private static partial void MobileFree(IntPtr value);

    private static JsonNode? Call(string operation, ulong handle = 0, string? argument = null)
    {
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
        attachment = await Task.Run(() => (ulong)(Call("connect", argument: hostId)
            ?? throw new IOException("Missing connection handle.")), cancel);
    }

    private async Task<string?> ReadAsync(CancellationToken cancel)
        => await Task.Run(() => Call("read", attachment)?.ToJsonString(), cancel);

    private async Task WriteAsync(string line, CancellationToken cancel)
        => await Task.Run(() => Call("write", attachment, line), cancel);

    private Task CloseAsync()
    {
        if (attachment != 0) Call("close", attachment);
        return Task.CompletedTask;
    }

    internal static Task<string> PairAsync(string invitation)
        => Task.Run(() => (string?)Call("pair", argument: invitation) ?? throw new IOException("Missing machine ID."));

    internal static Task<JsonArray> ListHostsAsync()
        => Task.Run(() => Call("list")!.AsArray());

    internal static Task ForgetAsync(string id)
        => Task.Run(() => Call("forget", argument: id));
}
#endif
