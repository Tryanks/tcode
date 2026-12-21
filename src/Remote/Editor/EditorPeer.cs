using System.Diagnostics;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Security.Cryptography.X509Certificates;
using Microsoft.Win32.SafeHandles;

namespace Tcode.Remote;

internal readonly record struct EditorPeer(int Id, long Started)
{
    private static long Start(Process process) => process.StartTime.ToUniversalTime().Ticks;

    internal bool Alive()
    {
        try
        {
            using var process = Process.GetProcessById(Id);
            return !process.HasExited && Start(process) == Started;
        }
        catch (Exception error) when (error is ArgumentException or InvalidOperationException or System.ComponentModel.Win32Exception)
        { return false; }
    }

    internal static void RequireOurExecutable(PipeStream pipe)
    {
        using var peer = Process.GetProcessById(PeerId(pipe));
        if (!SameExecutable(peer)) throw new UnauthorizedAccessException("The editor pipe belongs to a different application.");
    }

    private static bool SameExecutable(Process process)
    {
        var image = process.MainModule?.FileName;
        var self = Environment.ProcessPath;
        return image != null && self != null && string.Equals(image, self,
            OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal);
    }

    internal static async Task<EditorPeer> RequireZedAsync(PipeStream pipe, CancellationToken cancel)
    {
        static UnauthorizedAccessException Blocked() => new("Open this machine from Zed using Tcode's editor action.");
        using var proxy = Process.GetProcessById(PeerId(pipe));
        if (!SameExecutable(proxy)) throw Blocked();
        using var ssh = Process.GetProcessById(await ParentAsync(proxy, cancel));
        if (!string.Equals(Path.GetFileNameWithoutExtension(ssh.MainModule?.FileName), "ssh", StringComparison.OrdinalIgnoreCase))
            throw Blocked();
        using var zed = Process.GetProcessById(await ParentAsync(ssh, cancel));
        var peer = new EditorPeer(zed.Id, Start(zed));
        if (peer.Started > Start(ssh) || Start(ssh) > Start(proxy) || zed.MainModule?.FileName is not string path) throw Blocked();
        if (OperatingSystem.IsLinux())
        {
            var flags = (await File.ReadAllTextAsync($"/proc/{ssh.Id}/cmdline", cancel)).Split('\0');
            if (!Master(flags) || !TrustedLinux(zed.Id, path)) throw Blocked();
        }
        else if (OperatingSystem.IsMacOS())
        {
            var words = (await MacToolAsync("/bin/ps", ["-ww", "-p", ssh.Id.ToString(), "-o", "command="], cancel))
                .Split(' ', StringSplitOptions.RemoveEmptyEntries);
            if (!Master(words)) throw Blocked();
            const string requirement = "anchor apple generic and certificate leaf[subject.OU] = \"MQ55VZLNZQ\" " +
                "and (identifier \"dev.zed.Zed\" or identifier \"dev.zed.Zed-Preview\" or identifier \"dev.zed.Zed-Nightly\")";
            await MacToolAsync("/usr/bin/codesign", ["--verify", "--strict", "-R=" + requirement, path], cancel);
        }
        else if (!OperatingSystem.IsWindows() || !TrustedWindows(path)) throw Blocked();
        if (!peer.Alive() || ssh.HasExited || proxy.HasExited) throw Blocked();
        return peer;
    }

    internal static bool Master(string[] words)
    {
        const string flags = "BbcDEeFIiJLlmOoPpQRSWw";
        for (int i = 1; i < words.Length; i++)
        {
            var word = words[i];
            if (word == "--" || word.Length < 2 || word[0] != '-') return false;
            for (int j = 1; j < word.Length; j++)
            {
                char flag = word[j];
                if (!flags.Contains(flag)) continue;
                var value = j + 1 < word.Length ? word[(j + 1)..] : ++i < words.Length ? words[i] : "";
                if (flag == 'o')
                {
                    var setting = value.Split(['=', ' '], 2, StringSplitOptions.TrimEntries);
                    if (setting.Length == 2 && setting[0].Equals("ControlMaster", StringComparison.OrdinalIgnoreCase)
                        && setting[1].Equals("yes", StringComparison.OrdinalIgnoreCase)) return true;
                }
                break;
            }
        }
        return false;
    }

    private static async Task<int> ParentAsync(Process process, CancellationToken cancel)
    {
        if (OperatingSystem.IsWindows())
        {
            var status = NtQueryInformationProcess(process.SafeHandle, 0, out var info, Marshal.SizeOf<ProcessInfo>(), out _);
            if (status == 0 && info.Parent > 0) return checked((int)info.Parent);
        }
        else if (OperatingSystem.IsLinux())
        {
            var line = (await File.ReadAllLinesAsync($"/proc/{process.Id}/status", cancel))
                .FirstOrDefault(s => s.StartsWith("PPid:", StringComparison.Ordinal));
            if (line != null && int.TryParse(line.AsSpan(5), out int id) && id > 0) return id;
        }
        else if (OperatingSystem.IsMacOS())
        {
            var parent = await MacToolAsync("/bin/ps", ["-p", process.Id.ToString(), "-o", "ppid="], cancel);
            if (int.TryParse(parent, out int id) && id > 0) return id;
        }
        throw new UnauthorizedAccessException("The editor process could not be established.");
    }

    private static bool TrustedLinux(int pid, string path)
    {
        if (!OperatingSystem.IsLinux() || Path.GetFileName(path) != "zed-editor") return false;
        var directory = Directory.GetParent(path);
        var prefix = directory?.Name switch
        {
            "libexec" => directory.Parent,
            "zed" when directory.Parent?.Name == "lib" => directory.Parent.Parent,
            _ => null
        };
        if (prefix == null || !File.Exists(Path.Combine(prefix.FullName, "bin", "zed")) &&
            !File.Exists(Path.Combine(prefix.FullName, "bin", "zeditor"))) return false;
        var user = getuid();
        if (statx(-100, $"/proc/{pid}", 0, 8, out var process) != 0 || process.User != user ||
            statx(-100, path, 0, 8, out var binary) != 0 || binary.User != user && binary.User != 0) return false;
        return (File.GetUnixFileMode(path) & (UnixFileMode.GroupWrite | UnixFileMode.OtherWrite)) == 0;
    }

    private static async Task<string> MacToolAsync(string path, string[] args, CancellationToken cancel)
    {
        var info = new ProcessStartInfo(path)
        {
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true
        };
        foreach (var arg in args) info.ArgumentList.Add(arg);
        using var child = Process.Start(info) ?? throw new IOException("Cannot verify the editor.");
        var output = child.StandardOutput.ReadToEndAsync(cancel);
        var error = child.StandardError.ReadToEndAsync(cancel);
        try { await Task.WhenAll(child.WaitForExitAsync(cancel), output, error); }
        finally { if (!child.HasExited) child.Kill(); }
        if (child.ExitCode != 0) throw new UnauthorizedAccessException("Unrecognized editor.");
        return (await output).Trim();
    }

    private static unsafe bool TrustedWindows(string path)
    {
        if (!Path.GetFileName(path).Equals("Zed.exe", StringComparison.OrdinalIgnoreCase) ||
            string.Equals(Directory.GetParent(path)?.Name, "bin", StringComparison.OrdinalIgnoreCase)) return false;
        var verify = new Guid("00AAC56B-CD44-11D0-8CC2-00C04FC295EE");
        fixed (char* file = path)
        {
            var item = new TrustFile { Size = (uint)sizeof(TrustFile), Path = file };
            var check = new TrustData { Size = (uint)sizeof(TrustData), Choice = 2, Union = 1, File = &item, Flags = 0x1000, Action = 1 };
            try
            {
                if (WinVerifyTrust(-1, ref verify, &check) != 0) return false;
                var chain = WTHelperProvDataFromStateData(check.State);
                if (chain == 0) return false;
                var owner = WTHelperGetProvSignerFromChain(chain, 0, false, 0);
                if (owner == 0) return false;
                var itemCert = WTHelperGetProvCertFromChain(owner, 0);
                if (itemCert == null || itemCert->Context == null) return false;
                var cert = itemCert->Context;
                using var signer = X509CertificateLoader.LoadCertificate(new ReadOnlySpan<byte>(cert->Bytes, checked((int)cert->Length)));
                return signer.SubjectName.EnumerateRelativeDistinguishedNames().Any(name =>
                    !name.HasMultipleElements && name.GetSingleElementType().Value == "2.5.4.10" &&
                    name.GetSingleElementValue() == "Zed Industries Inc");
            }
            finally
            {
                check.Action = 2;
                _ = WinVerifyTrust(-1, ref verify, &check);
            }
        }
    }

    private static int PeerId(PipeStream pipe)
    {
        var handle = pipe.SafePipeHandle;
        if (OperatingSystem.IsWindows())
        {
            bool known = pipe is NamedPipeServerStream ? GetNamedPipeClientProcessId(handle, out int id) :
                GetNamedPipeServerProcessId(handle, out id);
            if (known && id > 0) return id;
        }
        else
        {
            uint length = 12;
            int level = OperatingSystem.IsLinux() ? 1 : 0;
            int option = OperatingSystem.IsLinux() ? 17 : 2;
            if (getsockopt(handle, level, option, out var peer, ref length) == 0 && length >= 4 && peer.Pid > 0)
                return peer.Pid;
        }
        throw new UnauthorizedAccessException("The editor pipe owner could not be verified.");
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct LocalPeer { internal int Pid; internal uint User, Group; }
    [StructLayout(LayoutKind.Explicit, Size = 256)]
    private struct FileStatus { [FieldOffset(20)] internal uint User; }
    [StructLayout(LayoutKind.Sequential)]
    private struct ProcessInfo { internal nint Exit, Environment, Mask, Priority, Id, Parent; }
    [StructLayout(LayoutKind.Sequential)]
    private unsafe struct TrustFile { internal uint Size; internal char* Path; internal nint Handle, Subject; }
    [StructLayout(LayoutKind.Sequential)]
    private unsafe struct TrustData
    {
        internal uint Size;
        internal nint Callback, Client;
        internal uint Choice, Revocation, Union;
        internal TrustFile* File;
        internal uint Action;
        internal nint State, Url;
        internal uint Flags, Context;
        internal nint SignatureSettings;
    }

    [StructLayout(LayoutKind.Sequential)]
    private unsafe struct ProviderCertificate { internal uint Size; internal Certificate* Context; }
    [StructLayout(LayoutKind.Sequential)]
    private unsafe struct Certificate { internal uint Encoding; internal byte* Bytes; internal uint Length; }

    [DllImport("wintrust.dll")] private static extern nint WTHelperProvDataFromStateData(nint state);
    [DllImport("wintrust.dll")] private static extern nint WTHelperGetProvSignerFromChain(nint chain, uint index, bool counter, uint counterIndex);
    [DllImport("wintrust.dll")] private static extern unsafe ProviderCertificate* WTHelperGetProvCertFromChain(nint signer, uint index);
    [DllImport("libc")] private static extern int getsockopt(SafePipeHandle socket, int level, int option, out LocalPeer peer, ref uint size);
    [DllImport("libc")] private static extern uint getuid();
    [DllImport("libc")] private static extern int statx(int fd, [MarshalAs(UnmanagedType.LPUTF8Str)] string path, int flags, uint mask, out FileStatus status);
    [DllImport("kernel32.dll")] private static extern bool GetNamedPipeClientProcessId(SafePipeHandle pipe, out int id);
    [DllImport("kernel32.dll")] private static extern bool GetNamedPipeServerProcessId(SafePipeHandle pipe, out int id);
    [DllImport("ntdll.dll")] private static extern int NtQueryInformationProcess(SafeProcessHandle process, int kind, out ProcessInfo data, int length, out int copied);
    [DllImport("wintrust.dll")] private static extern unsafe int WinVerifyTrust(nint window, ref Guid action, TrustData* data);
}
