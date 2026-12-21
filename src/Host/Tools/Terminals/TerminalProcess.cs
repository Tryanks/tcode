using System.Runtime.InteropServices;
using System.Text;

namespace Tcode.Host;

internal static partial class TerminalProcess
{
    private const string Darwin = "/usr/lib/libSystem.B.dylib";

    [LibraryImport(Darwin, EntryPoint = "proc_pidinfo")]
    private static unsafe partial int Info(int pid, int flavor, ulong argument, void* buffer, int length);

    [LibraryImport(Darwin, EntryPoint = "proc_listpids", SetLastError = true)]
    private static partial int Children(uint type, uint parent, out int child, int length);

    public static int Foreground(int shell)
    {
        if (OperatingSystem.IsLinux())
        {
            var stat = File.ReadAllText($"/proc/{shell}/stat");
            var fields = stat[(stat.LastIndexOf(')') + 2)..].Split(' ');
            return fields.Length > 5 && int.TryParse(fields[5], out var foreground) && foreground > 0 ? foreground : 0;
        }
        if (OperatingSystem.IsMacOS()) return MacForeground(shell);
        return 0;
    }

    public static bool Idle(int shell)
    {
        if (Foreground(shell) != shell) return false;
        if (OperatingSystem.IsLinux()) return NoLinuxChildren(shell);
        return OperatingSystem.IsMacOS() && Children(6, (uint)shell, out _, sizeof(int)) == 0 &&
            Marshal.GetLastPInvokeError() == 0;
    }

    private static bool NoLinuxChildren(int shell)
    {
        var file = $"/proc/{shell}/task/{shell}/children";
        if (File.Exists(file)) return string.IsNullOrWhiteSpace(File.ReadAllText(file));

        foreach (var directory in Directory.EnumerateDirectories("/proc"))
        {
            if (!int.TryParse(Path.GetFileName(directory), out _)) continue;
            string stat;
            try { stat = File.ReadAllText(Path.Combine(directory, "stat")); }
            catch (Exception error) when (error is FileNotFoundException or DirectoryNotFoundException) { continue; }
            int end = stat.LastIndexOf(')');
            if (end < 0 || stat.Length <= end + 4) return false;
            var parent = stat.AsSpan(end + 4);
            int length = parent.IndexOf(' ');
            if (length < 1 || !int.TryParse(parent[..length], out int id) || id == shell) return false;
        }
        return Foreground(shell) == shell;
    }

    public static string? DirectoryOf(int pid)
    {
        if (OperatingSystem.IsLinux()) return new DirectoryInfo($"/proc/{pid}/cwd").LinkTarget;
        return OperatingSystem.IsMacOS() ? MacDirectory(pid) : null;
    }

    // Darwin sys/proc_info.h, proc_bsdinfo.e_tpgid and proc_vnodepathinfo.pvi_cdir.vip_path on 64-bit macOS.
    [StructLayout(LayoutKind.Explicit, Size = 136)]
    private struct ProcessInfo
    {
        [FieldOffset(112)] public int TerminalGroup;
    }

    [StructLayout(LayoutKind.Explicit, Size = 2352)]
    private unsafe struct Paths
    {
        [FieldOffset(0)] public uint Device;
        [FieldOffset(152)] public fixed byte Directory[1024];
    }

    private static unsafe int MacForeground(int shell)
    {
        ProcessInfo info = default;
        return Info(shell, 3, 0, &info, sizeof(ProcessInfo)) == sizeof(ProcessInfo) ? info.TerminalGroup : 0;
    }

    private static unsafe string? MacDirectory(int pid)
    {
        Paths paths = default;
        if (Info(pid, 9, 0, &paths, sizeof(Paths)) != sizeof(Paths) || paths.Device == 0) return null;
        var bytes = new ReadOnlySpan<byte>(paths.Directory, 1024);
        int length = bytes.IndexOf((byte)0);
        return length > 0 && bytes[0] == '/' ? Encoding.UTF8.GetString(bytes[..length]) : null;
    }
}
