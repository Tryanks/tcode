using System.Diagnostics;
using System.Globalization;
using System.Net;
using System.Runtime.InteropServices;
using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed partial class DevelopmentServers : IAsyncDisposable
{
    private sealed record Listener(int Port, int Pid, string Name, string? Directory, long Started);
    private static readonly int[] Common = [3000, 3001, 4000, 4173, 4200, 4321, 5000, 5173, 5174, 8000, 8080, 8081, 8888, 9000];
    private readonly HostRuntime host;
    private readonly CancellationTokenSource done;
    private readonly Dictionary<(string Session, bool Scoped), JsonObject> previous = [];
    private Task? pumping;
    private Task<List<Listener>>? reading;

    public DevelopmentServers(HostRuntime host)
    {
        this.host = host;
        done = CancellationTokenSource.CreateLinkedTokenSource(host.Stopping);
        host.Topic("dev_servers", SnapshotAsync);
        host.Authorizing += Authorize;
    }

    private static void Authorize(HostCall call, string kind)
    {
        if (call.Type != "dev_servers") return;
        if (call.Peer.MachineId is not null || call.Peer.SpaceId is not null && !Flag(call.Peer.Policy?["preview"]))
            throw new ProtocolException("out_of_scope", "This space does not allow Preview.");
    }

    private Task<List<Listener>> Current()
    {
        if (reading is null or { IsCompleted: true }) reading = Task.Run(Scan, done.Token);
        return reading;
    }

    private static JsonObject Rank(List<Listener> listeners, string root, bool scoped)
    {
        var ranked = listeners.Where(l => l.Pid != Environment.ProcessId).Select(l =>
        {
            string? relative = null;
            if (l.Directory is { } cwd)
            {
                var path = Path.GetRelativePath(root, cwd);
                if (!Path.IsPathRooted(path) && path != ".." && !path.StartsWith($"..{Path.DirectorySeparatorChar}", StringComparison.Ordinal))
                    relative = path == "." ? "" : path.Replace(Path.DirectorySeparatorChar, '/');
            }
            return (Server: l, Relative: relative);
        }).Where(item => item.Relative != null || !scoped && item.Server.Port < 49152)
            .OrderBy(item => item.Relative == null)
            .ThenBy(item => item.Relative == null && !Common.Contains(item.Server.Port))
            .ThenByDescending(item => item.Server.Started)
            .ThenBy(item => item.Server.Port).ThenBy(item => item.Server.Pid)
            .DistinctBy(item => item.Server.Port);
        var rows = new JsonArray();
        foreach (var (server, relative) in ranked)
        {
            var row = new JsonObject { ["port"] = server.Port, ["pid"] = server.Pid, ["process"] = server.Name };
            if (relative is not null) row["cwd"] = relative;
            rows.Add(row);
        }
        return Wire.Tag("dev_servers_replaced", rows);
    }

    private async Task<JsonObject?> SnapshotAsync(HostCall call)
    {
        var root = host.Session(call.SessionId).Cwd;
        var listeners = await Current().WaitAsync(call.Cancel);
        var scoped = call.Peer.SpaceId is not null;
        var result = Rank(listeners, root, scoped);
        previous[(call.SessionId, scoped)] = result;
        pumping ??= PumpAsync();
        return result;
    }

    private async Task PumpAsync()
    {
        try
        {
            while (!done.IsCancellationRequested)
            {
                await Task.Delay(TimeSpan.FromSeconds(2), done.Token);
                var watched = host.Subscribers("dev_servers")
                    .Select(c => (c.SessionId, Scoped: c.Peer.SpaceId is not null)).ToHashSet();
                if (watched.Count == 0) break;
                foreach (var key in previous.Keys.Except(watched).ToArray()) previous.Remove(key);
                var listeners = await Current();
                foreach (var key in watched)
                {
                    if (!host.Sessions.TryGetValue(key.SessionId, out var session)) continue;
                    var message = Rank(listeners, session.Cwd, key.Scoped);
                    if (JsonNode.DeepEquals(previous.GetValueOrDefault(key), message)) continue;
                    previous[key] = message;
                    host.Publish("dev_servers", message,
                        c => c.SessionId == key.SessionId && (c.Peer.SpaceId is not null) == key.Scoped);
                }
            }
        }
        catch (OperationCanceledException) when (done.IsCancellationRequested) { }
        catch (Exception error) { host.Notify("error", Wire.Tag("external", error.Message)); }
        finally
        {
            previous.Clear();
            pumping = null;
        }
    }

    private static List<Listener> Scan()
    {
        if (OperatingSystem.IsLinux()) return Linux();
        if (OperatingSystem.IsWindows()) return Windows();
        if (OperatingSystem.IsMacOS()) return Mac();
        throw new ProtocolException("unsupported", "Development server discovery is unavailable on this host.");
    }

    private static bool Local(IPAddress address)
    {
        if (address.IsIPv4MappedToIPv6) address = address.MapToIPv4();
        return address.Equals(IPAddress.Any) || address.Equals(IPAddress.IPv6Any) || IPAddress.IsLoopback(address);
    }

    private static bool Application(string path)
        => !path.StartsWith("/System/", StringComparison.Ordinal) &&
           !path.Split('/').Any(segment => segment is "libexec" or "sbin" or "systemd");

    [LibraryImport("libc", EntryPoint = "getuid")]
    private static partial uint UserId();

    private static List<Listener> Linux()
    {
        var uid = UserId().ToString(CultureInfo.InvariantCulture);
        var sockets = new Dictionary<string, int>();
        foreach (var table in new[] { "/proc/self/net/tcp", "/proc/self/net/tcp6" })
        {
            if (!File.Exists(table)) continue;
            foreach (var line in File.ReadLines(table).Skip(1))
            {
                var fields = line.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries);
                if (fields.Length < 10 || fields[3] != "0A" || fields[7] != uid || fields[9] == "0") continue;
                var split = fields[1].Split(':');
                if (split.Length != 2 || split[0].Length is not (8 or 32) ||
                    !ushort.TryParse(split[1], NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var port)) continue;
                var bytes = Convert.FromHexString(split[0]);
                if (BitConverter.IsLittleEndian)
                    for (var i = 0; i < bytes.Length; i += 4) Array.Reverse(bytes, i, 4);
                if (Local(new IPAddress(bytes))) sockets[$"socket:[{fields[9]}]"] = port;
            }
        }
        var listeners = new List<Listener>();
        if (sockets.Count == 0) return listeners;
        foreach (var path in Directory.EnumerateDirectories("/proc"))
        {
            if (!int.TryParse(Path.GetFileName(path), out var pid) || pid == Environment.ProcessId) continue;
            try
            {
                var ports = new HashSet<int>();
                foreach (var fd in new DirectoryInfo(Path.Combine(path, "fd")).EnumerateFiles())
                    if (fd.LinkTarget is string socket && sockets.TryGetValue(socket, out var number)) ports.Add(number);
                if (ports.Count == 0) continue;
                var executable = new FileInfo(Path.Combine(path, "exe")).LinkTarget;
                if (executable is null || !Application(executable)) continue;
                var cwd = new DirectoryInfo(Path.Combine(path, "cwd")).LinkTarget;
                var stat = File.ReadAllText(Path.Combine(path, "stat"));
                var entries = stat[(stat.LastIndexOf(')') + 1)..].Split(' ', StringSplitOptions.RemoveEmptyEntries);
                long.TryParse(entries.ElementAtOrDefault(19), out var started);
                foreach (var port in ports) listeners.Add(new(port, pid, Path.GetFileName(executable), cwd, started));
            }
            catch (IOException) { }
            catch (UnauthorizedAccessException) { }
        }
        return listeners;
    }

    private static List<Listener> Mac()
    {
        var listeners = new List<Listener>();
        var info = new ProcessStartInfo("/usr/sbin/lsof")
        {
            RedirectStandardOutput = true,
            UseShellExecute = false,
            ArgumentList = { "-nP", "-a", "-u", UserId().ToString(CultureInfo.InvariantCulture), "-iTCP",
                "-sTCP:LISTEN", "-Fpcn" }
        };
        using var list = Process.Start(info) ?? throw new IOException("Could not read development server information.");
        int pid = 0;
        string name = "";
        while (list.StandardOutput.ReadLine() is { Length: > 0 } line)
        {
            if (line[0] == 'p') int.TryParse(line.AsSpan(1), out pid);
            if (line[0] == 'c') name = line[1..];
            if (line[0] != 'n' || pid <= 0 || pid == Environment.ProcessId) continue;
            var colon = line.LastIndexOf(':');
            if (colon < 2 || !ushort.TryParse(line.AsSpan(colon + 1), out var port)) continue;
            var address = line[1..colon].Trim('[', ']');
            if (address != "*" && (!IPAddress.TryParse(address, out var ip) || !Local(ip))) continue;
            try
            {
                using var process = Process.GetProcessById(pid);
                if (process.MainModule?.FileName is not string executable || !Application(executable)) continue;
                listeners.Add(new(port, pid, name, MacWorkingDirectory(pid), process.StartTime.Ticks));
            }
            catch (Exception e) when (e is ArgumentException or InvalidOperationException or System.ComponentModel.Win32Exception) { }
        }
        list.WaitForExit();
        return listeners;
    }

    public static string? MacWorkingDirectory(int pid)
    {
        var info = new ProcessStartInfo("/usr/sbin/lsof")
        {
            RedirectStandardOutput = true, UseShellExecute = false,
            ArgumentList = { "-nP", "-a", "-p", pid.ToString(CultureInfo.InvariantCulture), "-d", "cwd", "-Fn" }
        };
        using var proc = Process.Start(info);
        if (proc is null) return null;
        var rows = proc.StandardOutput.ReadToEnd();
        proc.WaitForExit();
        return rows.Split('\n').FirstOrDefault(line => line.StartsWith("n/", StringComparison.Ordinal))?[1..];
    }

    [LibraryImport("iphlpapi.dll", EntryPoint = "GetExtendedTcpTable")]
    private static partial uint TcpTable(nint table, ref int size, int sort, int family, int kind, uint reserved);

    private static List<Listener> Windows()
    {
        var listeners = new List<Listener>();
        using var ownProcess = Process.GetCurrentProcess();
        var currentSession = ownProcess.SessionId;
        var system = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        foreach (var family in new[] { 2, 23 })
        {
            int length = 0;
            if (TcpTable(0, ref length, 0, family, 3, 0) != 122 || length < 4) continue;
            var data = Marshal.AllocHGlobal(length);
            try
            {
                if (TcpTable(data, ref length, 0, family, 3, 0) != 0) continue;
                var count = Marshal.ReadInt32(data);
                var size = family == 2 ? 24 : 56;
                for (var i = 0; i < count && i < (length - 4) / size; i++)
                {
                    var row = data + 4 + i * size;
                    var bytes = new byte[family == 2 ? 4 : 16];
                    Marshal.Copy(row + (family == 2 ? 4 : 0), bytes, 0, bytes.Length);
                    if (!Local(new IPAddress(bytes))) continue;
                    var port = (ushort)IPAddress.NetworkToHostOrder(Marshal.ReadInt16(row, family == 2 ? 8 : 20));
                    var pid = Marshal.ReadInt32(row, size - 4);
                    if (pid <= 0 || pid == Environment.ProcessId) continue;
                    try
                    {
                        using var process = Process.GetProcessById(pid);
                        if (process.SessionId != currentSession || process.MainModule?.FileName is not string path ||
                            system.Length > 0 && path.StartsWith(system + "\\", StringComparison.OrdinalIgnoreCase)) continue;
                        listeners.Add(new(port, pid, process.ProcessName, null, process.StartTime.Ticks));
                    }
                    catch (Exception e) when (e is ArgumentException or InvalidOperationException or System.ComponentModel.Win32Exception) { }
                }
            }
            finally { Marshal.FreeHGlobal(data); }
        }
        return listeners;
    }

    public async ValueTask DisposeAsync()
    {
        host.Authorizing -= Authorize;
        done.Cancel();
        if (pumping is { } task) await task;
        done.Dispose();
    }
}
