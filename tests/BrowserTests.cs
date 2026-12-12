using System.Diagnostics;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Tests;

[TestClass]
public sealed class BrowserTests
{
    [TestMethod]
    public async Task TcodeItselfServesTheBrowserWithARequiredEphemeralLink()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-page-");
        var output = Environment.GetEnvironmentVariable("TCODE_PUBLISHED") ?? AppContext.BaseDirectory;
        var binary = Path.Combine(output, OperatingSystem.IsWindows() ? "Tcode.exe" : "Tcode");
        var options = new ProcessStartInfo(Path.GetFullPath(binary))
        {
            WorkingDirectory = directory.FullName,
            ArgumentList = { "--browser-only", "." },
            Environment = { ["TCODE_HOME"] = directory.FullName },
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            UseShellExecute = false,
            CreateNoWindow = true
        };
        using var application = Process.Start(options)!;
        try
        {
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(30));
            var line = await application.StandardOutput.ReadLineAsync(timeout.Token);
            if (line == null) Assert.Fail(await application.StandardError.ReadToEndAsync(timeout.Token));
            const string prefix = "Serving at ";
            Assert.IsTrue(line.StartsWith(prefix, StringComparison.Ordinal));
            var uri = new Uri(line[prefix.Length..]);
            Assert.IsTrue(uri.IsLoopback && uri.Query.Length > 3);
            using var http = new HttpClient(new HttpClientHandler { UseProxy = false });
            using var bare = await http.GetAsync(new Uri(uri, "/"), timeout.Token);
            Assert.IsFalse(bare.IsSuccessStatusCode);
            string page = await http.GetStringAsync(uri, timeout.Token);
            Assert.IsTrue(page.Contains("<title>Tcode</title>", StringComparison.Ordinal));
            foreach (string script in new[] { "fuju_domweb.core.js", "fuju_remote.js" })
            {
                Assert.IsTrue(page.Contains(script, StringComparison.Ordinal));
                using var asset = await http.GetAsync(new Uri(uri, script + uri.Query), timeout.Token);
                Assert.IsTrue(asset.IsSuccessStatusCode);
            }
        }
        finally
        {
            if (!application.HasExited) application.Kill(entireProcessTree: true);
            await application.WaitForExitAsync();
            directory.Delete(true);
        }
    }
}
