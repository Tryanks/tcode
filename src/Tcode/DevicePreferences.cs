using System.Text.Json;
using System.Text.Json.Nodes;
using System.Runtime.InteropServices;
using Fuju;

namespace Tcode;

// Shared with the original native clients (mobile.json) and web client (tcode.preferences).
// Update just the requested path; connection state and unknown fields belong to other clients.
internal static partial class DevicePreferences
{
    private static readonly object Gate = new();
    internal static event Action? Changed;
    internal static string? Error { get; private set; }
#if !TCODE_BROWSER
    private static string DirectoryPath => Connection.DeviceDataDirectory;
    private static string FilePath => Path.Combine(DirectoryPath, "mobile.json");
    private static string? cachedPath;
    private static DateTime cachedTime;
    private static long cachedLength;
    private static JsonObject? cachedPreferences;

#if IOS
    [LibraryImport("__Internal", EntryPoint = "flock", SetLastError = true)]
#else
    [LibraryImport("libc", EntryPoint = "flock", SetLastError = true)]
#endif
    private static partial int Flock(int descriptor, int operation);

    private static FileStream AcquireLock()
    {
        Directory.CreateDirectory(DirectoryPath);
        string name = Path.Combine(DirectoryPath, "mobile.lock");
        var options = new FileStreamOptions { Mode = FileMode.OpenOrCreate, Access = FileAccess.ReadWrite, Share = FileShare.ReadWrite };
        if (!OperatingSystem.IsWindows()) options.UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite;
        long until = Environment.TickCount64 + 3000;
        while (true)
        {
            FileStream? stream = null;
            try
            {
                stream = new FileStream(name, options);
                if (OperatingSystem.IsWindows()) stream.Lock(0, long.MaxValue);
                else if (Flock(stream.SafeFileHandle.DangerousGetHandle().ToInt32(), 2 | 4) != 0)
                    throw new IOException("The device preferences are in use.");
                return stream;
            }
            catch (IOException) when (Environment.TickCount64 < until)
            {
                stream?.Dispose();
                Thread.Sleep(6);
            }
            catch { stream?.Dispose(); throw; }
        }
    }
#endif

    private static JsonObject Load(bool force = false)
    {
#if TCODE_BROWSER
        return JsonNode.Parse(BrowserStorage.Get("tcode.preferences") ?? "{}")?.AsObject() ?? new();
#else
        var file = new FileInfo(FilePath);
        if (!file.Exists) return new();
        if (!force && cachedPreferences != null && cachedPath == file.FullName &&
            cachedTime == file.LastWriteTimeUtc && cachedLength == file.Length) return cachedPreferences;
        using var stream = new FileStream(file.FullName, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
        var obj = JsonNode.Parse(stream) as JsonObject ?? throw new InvalidDataException("mobile.json must contain an object.");
        cachedPath = file.FullName;
        cachedTime = file.LastWriteTimeUtc;
        cachedLength = file.Length;
        return cachedPreferences = obj;
#endif
    }

    private static JsonNode? Find(JsonObject root, string[] path)
    {
        JsonNode? current = root;
        foreach (var key in path) current = (current as JsonObject)?[key];
        return current;
    }

    internal static JsonNode? Read(params string[] path)
    {
        lock (Gate)
        {
            try { return Find(Load(), path)?.DeepClone(); }
            catch (Exception ex) { Error = ex.Message; return null; }
        }
    }

    internal static void Save(JsonNode? value, params string[] path)
    {
        if (path.Length == 0) throw new ArgumentException("A preference path is required.", nameof(path));
        Update(root =>
        {
            if (JsonNode.DeepEquals(Find(root, path), value)) return false;
            var node = root;
            foreach (var key in path.SkipLast(1))
            {
                if (node[key] == null) node[key] = new JsonObject();
                node = node[key] as JsonObject ?? throw new InvalidDataException($"Invalid stored preference {key}.");
            }
            if (value == null) node.Remove(path[^1]);
            else node[path[^1]] = value.DeepClone();
            return true;
        });
    }

    internal static void RestoreDefaults() => Update(root =>
    {
        bool changed = false;
        foreach (var key in new[] { "appearance", "language", "device_name", "remote_attachment_limit_mib", "system_notifications" })
            changed |= root.Remove(key);
        return changed;
    });

    private static void Update(Func<JsonObject, bool> edit)
    {
        lock (Gate)
        {
            try
            {
#if !TCODE_BROWSER
                using var guard = AcquireLock();
#endif
                var root = Load(force: true);
                if (!edit(root)) return;
#if TCODE_BROWSER
                BrowserStorage.Set("tcode.preferences", root.ToJsonString());
#else
                var staging = FilePath + ".fuju-tmp";
                var options = new FileStreamOptions { Access = FileAccess.Write, Mode = FileMode.Create, Share = FileShare.None };
                if (!OperatingSystem.IsWindows()) options.UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite;
                using (var writer = new FileStream(staging, options))
                {
                    using (var json = new Utf8JsonWriter(writer, new JsonWriterOptions { Indented = true })) root.WriteTo(json);
                    writer.Flush(flushToDisk: true);
                }
                File.Move(staging, FilePath, overwrite: true);
                cachedPreferences = null;
#endif
                Error = null;
            }
            catch (Exception ex)
            {
#if !TCODE_BROWSER
                cachedPreferences = null;
#endif
                Error = ex.Message;
            }
        }
        Changed?.Invoke();
    }

#if TCODE_DESKTOP
    internal static string WindowPlacementKey
    {
        get
        {
            var path = Path.GetFullPath(DirectoryPath);
            var digest = System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(path));
            return "Tcode-" + Convert.ToHexString(digest.AsSpan(0, 12));
        }
    }
#endif

    internal static void SaveWindow(Size normalSize, bool maximized) => Update(root =>
    {
        var size = new JsonArray((int)normalSize.Width, (int)normalSize.Height);
        if (JsonNode.DeepEquals(root["window_size"], size) && (bool?)root["window_maximized"] == maximized)
            return false;
        root["window_size"] = size;
        root["window_maximized"] = maximized;
        return true;
    });

    internal static Size WindowSize
    {
        get
        {
            if (Read("window_size") is JsonArray { Count: 2 } size &&
                size[0] is JsonValue w && w.TryGetValue<int>(out var width) && width > 0 &&
                size[1] is JsonValue h && h.TryGetValue<int>(out var height) && height > 0)
                return new Size(width, height);
            return new Size(1200, 800);
        }
    }

    internal static string? LastHost
    {
#if TCODE_BROWSER
        get => BrowserStorage.Get("tcode.last_host");
        set
        {
            if (value == null) BrowserStorage.Remove("tcode.last_host");
            else BrowserStorage.Set("tcode.last_host", value);
        }
#else
        get => Read("last_host_id") is JsonValue v && v.TryGetValue<string>(out var host) ? host : null;
        set => Save(value, "last_host_id");
#endif
    }

    internal static uint RemoteAttachmentLimit => Read("remote_attachment_limit_mib") is JsonValue v
        && v.TryGetValue<uint>(out var size) ? size : 2;
}
