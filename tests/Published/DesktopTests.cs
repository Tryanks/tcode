#if DESKTOP_TESTS
using System.Diagnostics;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;

namespace Tcode.Published.Tests;

[TestClass]
public sealed class DesktopTests
{
    [TestMethod]
    public async Task InstalledClientOpensAWindowAndStartsItsOwnHost()
    {
        await using var app = new Package();
        await CheckWindow(app, reopening: false);
        if (OperatingSystem.IsWindows()) await CheckWindow(app, reopening: true);
    }

    private static async Task CheckWindow(Package app, bool reopening)
    {
        using var client = app.Launch("desktop", "--open-latest");
        var errors = client.StandardError.ReadToEndAsync(app.Token);
        var output = client.StandardOutput.BaseStream.CopyToAsync(Stream.Null, app.Token);
        try
        {
            bool ready = false;
            for (int attempt = 0; attempt < 60; attempt++)
            {
                if (client.HasExited) Assert.Fail($"Desktop exited with {client.ExitCode}. {await errors}");
                var host = await app.Run("desktop", null, "status");
                if (host.Code == 0 && host.Output.Contains("Tcode host ready") && await WindowVisible(client))
                {
                    ready = true;
                    break;
                }
                await Task.Delay(250, app.Token);
            }
            Assert.IsTrue(ready, "No window and running host were observed together.");
            if (!reopening)
            {
                await ObserveWindow(app, client.Id);
                await EnableWebFromAnotherWindow(app);
            }
            if (OperatingSystem.IsWindows())
            {
                if (reopening) await Windows.WaitForState(client, true, app.Token);
                await Windows.SetMaximized(client, !reopening, app.Token);
                Assert.IsTrue(client.CloseMainWindow());
                await client.WaitForExitAsync(app.Token);
                Assert.AreEqual(0, client.ExitCode, await errors);
            }
        }
        finally
        {
            if (!client.HasExited) client.Kill(entireProcessTree: true);
            await client.WaitForExitAsync();
            await output;
        }
    }

    private static async Task ObserveWindow(Package app, int pid)
    {
        var report = await app.Run("desktop", null, "--cu-smoke", "--pid", pid.ToString());
        Assert.AreEqual(0, report.Code, report.Error);
        if (OperatingSystem.IsLinux())
        {
            Assert.Contains("unsupported", report.Output);
            return;
        }
        var windows = report.Output.Split('\n').Where(line => line.StartsWith("  [@r", StringComparison.Ordinal)).ToList();
        Assert.IsNotEmpty(windows, "The diagnostic did not find the running Tcode window.");
        Assert.IsTrue(windows.All(line => line.Contains($" pid={pid} ", StringComparison.Ordinal)));
        bool observed = windows.Any(line => line.Contains(" node(s), text_sparse=", StringComparison.Ordinal));
        if (observed) return;
        Assert.IsTrue(OperatingSystem.IsMacOS() && windows.All(line =>
            line.EndsWith("Accessibility permission is required.", StringComparison.Ordinal)), report.Output);
    }

    private static class Windows
    {
        private const int Maximize = 3;
        private const int Restore = 9;

        [DllImport("user32")] private static extern bool ShowWindowAsync(nint window, int command);
        [DllImport("user32")] private static extern bool IsZoomed(nint window);

        internal static async Task SetMaximized(Process client, bool maximized, CancellationToken token)
        {
            Assert.IsTrue(ShowWindowAsync(client.MainWindowHandle, maximized ? Maximize : Restore));
            await WaitForState(client, maximized, token);
        }

        internal static async Task WaitForState(Process client, bool maximized, CancellationToken token)
        {
            while (!client.HasExited)
            {
                if (await WindowVisible(client) && IsZoomed(client.MainWindowHandle) == maximized) return;
                await Task.Delay(100, token);
            }
            Assert.Fail($"Client exited with {client.ExitCode} before reaching the requested window state.");
        }
    }

    private static async Task EnableWebFromAnotherWindow(Package app)
    {
        using var free = new TcpListener(IPAddress.Loopback, 0);
        free.Start();
        var address = (IPEndPoint)free.LocalEndpoint;
        free.Stop();
        using var sibling = app.Launch("desktop", "--web", "--listen", "127.0.0.1", "--port", address.Port.ToString());
        var errors = sibling.StandardError.ReadToEndAsync(app.Token);
        var output = sibling.StandardOutput.BaseStream.CopyToAsync(Stream.Null, app.Token);
        try
        {
            for (int attempt = 0; attempt < 80; attempt++)
            {
                if (sibling.HasExited) Assert.Fail($"Second window exited with {sibling.ExitCode}. {await errors}");
                if (await WindowVisible(sibling))
                {
                    using var client = new TcpClient();
                    try
                    {
                        await client.ConnectAsync(address.Address, address.Port, app.Token);
                        return;
                    }
                    catch (SocketException e) when (e.SocketErrorCode == SocketError.ConnectionRefused) { }
                }
                await Task.Delay(250, app.Token);
            }
            Assert.Fail("Second window did not start browser access on the running desktop host.");
        }
        finally
        {
            if (!sibling.HasExited) sibling.Kill(entireProcessTree: true);
            await sibling.WaitForExitAsync();
            await output;
        }
    }

    private static async Task<bool> WindowVisible(Process client)
    {
        if (OperatingSystem.IsWindows())
        {
            client.Refresh();
            return client.MainWindowHandle != 0;
        }
        if (OperatingSystem.IsLinux())
        {
            using var lookup = Process.Start(new ProcessStartInfo("xdotool")
            {
                ArgumentList = { "search", "--onlyvisible", "--pid", client.Id.ToString() },
                RedirectStandardOutput = true,
                UseShellExecute = false
            })!;
            string ids = await lookup.StandardOutput.ReadToEndAsync();
            await lookup.WaitForExitAsync();
            return lookup.ExitCode == 0 && !string.IsNullOrWhiteSpace(ids);
        }
        return MacWindows.HasVisibleWindow(client.Id);
    }

    // Query the owner's PID and window layer. No titles or screen contents
    // are needed and no Accessibility or Automation grant is required.
    private static class MacWindows
    {
        private const string Foundation = "/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation";
        private const string Graphics = "/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics";
        [DllImport(Foundation)] private static extern nint CFArrayGetCount(nint items);
        [DllImport(Foundation)] private static extern nint CFArrayGetValueAtIndex(nint items, nint index);
        [DllImport(Foundation)] private static extern nint CFDictionaryGetValue(nint dictionary, nint key);
        [DllImport(Foundation)] private static extern byte CFNumberGetValue(nint value, nint type, out int result);
        [DllImport(Foundation)] private static extern void CFRelease(nint value);
        [DllImport(Graphics)] private static extern nint CGWindowListCopyWindowInfo(uint flags, uint relativeToWindow);
        private static readonly nint module = NativeLibrary.Load(Graphics);
        private static readonly nint owner = Marshal.ReadIntPtr(NativeLibrary.GetExport(module, "kCGWindowOwnerPID"));
        private static readonly nint layer = Marshal.ReadIntPtr(NativeLibrary.GetExport(module, "kCGWindowLayer"));

        internal static bool HasVisibleWindow(int pid)
        {
            var items = CGWindowListCopyWindowInfo(1 | 16, 0);
            if (items == 0) return false;
            try
            {
                for (int i = 0; i < CFArrayGetCount(items); i++)
                {
                    var row = CFArrayGetValueAtIndex(items, i);
                    if (Number(row, owner) == pid && Number(row, layer) == 0) return true;
                }
                return false;
            }
            finally { CFRelease(items); }
        }

        private static int Number(nint row, nint key)
        {
            var value = CFDictionaryGetValue(row, key);
            return value != 0 && CFNumberGetValue(value, 3, out int number) != 0 ? number : -1;
        }
    }
}
#endif
