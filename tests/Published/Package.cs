using System.Diagnostics;
using System.Net;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;

namespace Tcode.Published.Tests;

internal sealed class Package : IAsyncDisposable
{
    private readonly DirectoryInfo data = Directory.CreateTempSubdirectory("tcode-published-");
    private readonly CancellationTokenSource timeout = new(TimeSpan.FromMinutes(2));
    private readonly string executable;
    private Process? server;
    private string fingerprint = "";
    private string publicKey = "";

    internal CancellationToken Token => timeout.Token;
    internal Uri Origin { get; private set; } = null!;
    internal string PublicKey => publicKey;
    internal string? EarlierProfile { get; set; }
    internal string Profile(string name) => Path.Combine(data.FullName, name);

    internal Package()
    {
        var published = Environment.GetEnvironmentVariable("TCODE_PUBLISHED")
            ?? throw new InvalidOperationException("Set TCODE_PUBLISHED to a published desktop directory.");
        var filename = OperatingSystem.IsWindows() ? "Tcode.exe" : "Tcode";
        executable = Path.GetFullPath(Path.Combine(published, filename));
        Assert.IsTrue(File.Exists(executable), $"Missing {filename} in {published}");
    }

    internal Process Launch(string profile, params string[] args)
    {
        var info = new ProcessStartInfo(executable)
        {
            RedirectStandardInput = true, RedirectStandardError = true, RedirectStandardOutput = true,
            UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = data.FullName
        };
        foreach (var arg in args) info.ArgumentList.Add(arg);
        info.Environment["TCODE_DISABLE_STARTUP_CHECKS"] = "1";
        info.Environment["TCODE_DATA_DIR"] = Profile(profile);
        info.Environment["LEGACY_TCODE_DATA_DIR"] = EarlierProfile;
        if (OperatingSystem.IsLinux() && BrowserHome != null)
        {
            info.Environment["HOME"] = BrowserHome;
            info.Environment["XDG_CONFIG_HOME"] = Path.Join(BrowserHome, ".config");
        }
        info.Environment.Remove("TCODE_PASSWORD");
        info.Environment.Remove("TCODE_PASSWORD_FILE");
        return Process.Start(info)!;
    }

    internal async Task<(int Code, string Output, string Error)> Run(string profile, string? input, params string[] args)
    {
        using var process = Launch(profile, args);
        var output = process.StandardOutput.ReadToEndAsync(Token);
        var error = process.StandardError.ReadToEndAsync(Token);
        try
        {
            if (input != null) await process.StandardInput.WriteLineAsync(input);
            process.StandardInput.Close();
            await process.WaitForExitAsync(Token);
            return (process.ExitCode, await output, await error);
        }
        finally
        {
            if (!process.HasExited)
            {
                process.Kill(entireProcessTree: true);
                await process.WaitForExitAsync();
            }
        }
    }

    internal async Task<string> Command(string profile, params string[] args)
    {
        var (code, output, error) = await Run(profile, null, args);
        Assert.AreEqual(0, code, error);
        return output.Trim();
    }

    internal string? BrowserHome { get; set; }

    internal async Task Start(bool native)
    {
        if (Origin == null)
        {
            using var available = new TcpListener(IPAddress.Loopback, 0);
            available.Start();
            Origin = new Uri($"https://{available.LocalEndpoint}/");
        }
        using var udp = new UdpClient(new IPEndPoint(IPAddress.Loopback, 0));
        var remote = ((IPEndPoint)udp.Client.LocalEndPoint!).Port;
        udp.Close();
        var args = new List<string> { "serve", "--exit-on-stdin-close", "--browser-listen", Origin.Authority, "--no-advertise", "--traverse", "off" };
        if (native) args.AddRange(["--port", remote.ToString()]);
        else args.Add("--browser-only");
        server = Launch("server", args.ToArray());
        fingerprint = "";
        const string hash = "TLS SHA-256 ";
        var ready = false;
        while (await server.StandardError.ReadLineAsync(Token) is { } line)
        {
            if (line.StartsWith(hash, StringComparison.Ordinal)) fingerprint = line[hash.Length..];
            if (line.StartsWith("Tcode:", StringComparison.OrdinalIgnoreCase)) Assert.Fail(line);
            if (fingerprint.Length > 0 && (!native || line.StartsWith("Remote access is running.", StringComparison.Ordinal)))
            {
                ready = true;
                break;
            }
        }
        Assert.IsTrue(ready, "Published host exited before becoming ready.");
        using var http = new HttpClient(new HttpClientHandler
        {
            UseProxy = false,
            ServerCertificateCustomValidationCallback = (_, cert, _, _) =>
            {
                if (cert?.GetCertHashString(HashAlgorithmName.SHA256) != fingerprint) return false;
                publicKey = Convert.ToBase64String(SHA256.HashData(cert.PublicKey.ExportSubjectPublicKeyInfo()));
                return true;
            }
        }) { BaseAddress = Origin };
        using var page = await http.GetAsync("/", Token);
        Assert.AreEqual(HttpStatusCode.OK, page.StatusCode);
        Assert.IsTrue(page.Headers.Contains("Content-Security-Policy"));
        StringAssert.Contains(await page.Content.ReadAsStringAsync(Token), "_framework/");
        using var state = await http.GetAsync("/auth/state", Token);
        Assert.AreEqual(HttpStatusCode.OK, state.StatusCode);
        using var link = await http.GetAsync("/?token=invalid", Token);
        Assert.AreEqual(HttpStatusCode.Forbidden, link.StatusCode);
    }

    internal async Task Stop()
    {
        if (server == null) return;
        using var child = server;
        server = null;
        try
        {
            var errors = child.StandardError.ReadToEndAsync(Token);
            child.StandardInput.Close();
            await child.WaitForExitAsync(Token);
            Assert.AreEqual(0, child.ExitCode, await errors);
        }
        finally
        {
            if (!child.HasExited)
            {
                child.Kill(entireProcessTree: true);
                await child.WaitForExitAsync();
            }
        }
    }

    public async ValueTask DisposeAsync()
    {
        try { await Stop(); }
        finally
        {
            timeout.Dispose();
            data.Delete(recursive: true);
        }
    }
}
