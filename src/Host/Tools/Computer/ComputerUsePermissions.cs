using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text.Json.Nodes;

namespace Tcode.Host;

public static partial class ComputerUsePermissions
{
    private const string ApplicationServices = "/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices";
    private const string CoreGraphics = "/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics";
    private const string CoreFoundation = "/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation";
    private const string Security = "/System/Library/Frameworks/Security.framework/Security";

    [LibraryImport(ApplicationServices)]
    private static partial byte AXIsProcessTrusted();

    [LibraryImport(ApplicationServices)]
    private static partial byte AXIsProcessTrustedWithOptions(nint options);

    [LibraryImport(CoreGraphics)]
    private static partial byte CGPreflightScreenCaptureAccess();

    [LibraryImport(CoreGraphics)]
    private static partial byte CGRequestScreenCaptureAccess();

    [LibraryImport(Security)]
    private static partial int SecCodeCopySelf(uint flags, out nint code);

    [LibraryImport(Security)]
    private static partial int SecCodeCheckValidity(nint code, uint flags, nint requirement);

    [LibraryImport(CoreFoundation)]
    private static partial nint CFDictionaryCreate(nint allocator, in nint keys, in nint values, nint count,
        nint keyCallbacks, nint valueCallbacks);

    [LibraryImport(CoreFoundation)]
    private static partial void CFRelease(nint instance);

    public static JsonObject Status()
    {
        if (!OperatingSystem.IsMacOS())
            return new() { ["platform"] = OperatingSystem.IsWindows() ? "not_required" : "unsupported" };
        return new()
        {
            ["platform"] = "mac_os",
            ["status"] = new JsonObject
            {
                ["accessibility"] = AXIsProcessTrusted() != 0,
                ["screen_recording"] = CGPreflightScreenCaptureAccess() != 0
            }
        };
    }

    public static bool CodeChangedOnDisk()
    {
        if (!OperatingSystem.IsMacOS() || SecCodeCopySelf(0, out var code) != 0 || code == 0) return false;
        try { return SecCodeCheckValidity(code, 0, 0) == -67034; }
        finally { CFRelease(code); }
    }

    public static bool Request(string kind)
    {
        if (!OperatingSystem.IsMacOS()) return OperatingSystem.IsWindows();
        if (kind == "screen_recording") return CGRequestScreenCaptureAccess() != 0;
        if (kind != "accessibility") throw new ArgumentException("Unknown permission.", nameof(kind));
        var services = NativeLibrary.Load(ApplicationServices);
        try
        {
            var foundation = NativeLibrary.Load(CoreFoundation);
            try
            {
                var key = Marshal.ReadIntPtr(NativeLibrary.GetExport(services, "kAXTrustedCheckOptionPrompt"));
                var yes = Marshal.ReadIntPtr(NativeLibrary.GetExport(foundation, "kCFBooleanTrue"));
                var options = CFDictionaryCreate(0, key, yes, 1, 0, 0);
                if (options == 0) throw new InvalidOperationException("Could not prepare the accessibility prompt.");
                try { return AXIsProcessTrustedWithOptions(options) != 0; }
                finally { CFRelease(options); }
            }
            finally { NativeLibrary.Free(foundation); }
        }
        finally { NativeLibrary.Free(services); }
    }

    public static void OpenSettings(string kind)
    {
        if (!OperatingSystem.IsMacOS()) return;
        var pane = kind switch
        {
            "accessibility" => "Privacy_Accessibility",
            "screen_recording" => "Privacy_ScreenCapture",
            _ => throw new ArgumentException("Unknown permission.", nameof(kind))
        };
        Start("/usr/bin/open", $"x-apple.systempreferences:com.apple.preference.security?{pane}");
    }

    public static void RelaunchApplication()
    {
        var path = Environment.ProcessPath ?? throw new InvalidOperationException("Unknown application path.");
        if (OperatingSystem.IsMacOS())
            for (var folder = new FileInfo(path).Directory; folder is not null; folder = folder.Parent)
                if (folder.Extension.Equals(".app", StringComparison.OrdinalIgnoreCase))
                {
                    Start("/usr/bin/open", "-n", folder.FullName);
                    return;
                }
        Start(path);
    }

    private static void Start(string binary, params string[] arguments)
    {
        var info = new ProcessStartInfo(binary) { UseShellExecute = false };
        foreach (var argument in arguments) info.ArgumentList.Add(argument);
        using var process = Process.Start(info) ?? throw new IOException($"Could not launch {binary}.");
    }
}
