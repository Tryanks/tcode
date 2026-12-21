using System.Globalization;
using System.Net;
using System.Net.Http.Headers;
using System.Reflection;
using System.Text.Json.Nodes;

namespace Tcode.Host;

internal sealed class ReleaseChecks(HttpMessageHandler? handler = null) : IHostModule, IAsyncDisposable
{
    private readonly HttpClient client = new(handler ?? new HttpClientHandler { AllowAutoRedirect = false })
    {
        Timeout = TimeSpan.FromSeconds(10), MaxResponseContentBufferSize = 4 * 1024 * 1024
    };
    private HostRuntime host = null!;
    private Task? pending;
    private EntityTagHeaderValue? tag;
    private JsonObject? release;
    private JsonObject status = null!;
    internal static readonly string Version = typeof(ReleaseChecks).Assembly
        .GetCustomAttribute<AssemblyInformationalVersionAttribute>()!.InformationalVersion.Split('+')[0];

    public void Register(HostRuntime runtime)
    {
        host = runtime;
        host.Extras["tcode_update"] = status = new JsonObject
        {
            ["current"] = Version, ["latest"] = null, ["release_url"] = null,
            ["update_available"] = false, ["checking"] = false, ["check_error"] = null
        };
        host.VersionCheckRequested += Refresh;
    }

    private void Refresh()
    {
        if (pending is { IsCompleted: false } || host.Stopping.IsCancellationRequested) return;
        status["checking"] = true;
        host.Invalidate("providers");
        pending = ReadAsync();
    }

    private async Task ReadAsync()
    {
        try
        {
            using var request = new HttpRequestMessage(HttpMethod.Get, "https://api.github.com/repos/Tryanks/tcode/releases/latest");
            request.Headers.UserAgent.ParseAdd("Tcode/" + Version);
            request.Headers.Accept.ParseAdd("application/vnd.github+json");
            if (tag != null) request.Headers.IfNoneMatch.Add(tag);
            using var response = await client.SendAsync(request, host.Stopping);
            if (response.StatusCode != HttpStatusCode.NotModified)
            {
                response.EnsureSuccessStatusCode();
                var next = JsonNode.Parse(await response.Content.ReadAsStringAsync(host.Stopping))!.AsObject();
                if (!IsReleaseUrl((string?)next["html_url"]) || string.IsNullOrWhiteSpace((string?)next["tag_name"]))
                    throw new InvalidDataException("Invalid Tcode release metadata.");
                release = next;
                tag = response.Headers.ETag;
            }
            if (release == null) throw new InvalidDataException("Missing Tcode release metadata.");
            string latest = release.Required("tag_name").TrimStart('v');
            bool available = IsUpdate(Version, latest, (bool?)release["prerelease"] == true);
            bool notify = available && (string?)status["latest"] != latest;
            status["latest"] = latest;
            status["release_url"] = release["html_url"]!.DeepClone();
            status["update_available"] = available;
            status["check_error"] = null;
            if (notify) host.Notify("notice", Wire.Tag("tcode_update_available", new JsonObject { ["version"] = latest }));
        }
        catch (OperationCanceledException) when (host.Stopping.IsCancellationRequested) { }
        catch (Exception error)
        {
            status["check_error"] = error.Message;
        }
        finally
        {
            status["checking"] = false;
            if (!host.Stopping.IsCancellationRequested) host.Invalidate("providers");
        }
    }

    internal static bool IsReleaseUrl(string? url) =>
        Uri.TryCreate(url, UriKind.Absolute, out var target) && target.Scheme == Uri.UriSchemeHttps &&
        target.IsDefaultPort && target.UserInfo.Length == 0 && target.Host == "github.com" &&
        target.AbsolutePath.StartsWith("/Tryanks/tcode/releases/tag/", StringComparison.OrdinalIgnoreCase);

    internal static bool IsUpdate(string current, string latest, bool prerelease)
    {
        if (!TryParse(current, out var installed, out var preview) ||
            !TryParse(latest, out var release, out var previewRelease)) return false;
        if (!preview && (prerelease || previewRelease)) return false;
        return release.CompareTo(installed) > 0 || release == installed && preview && !previewRelease;

        static bool TryParse(string value, out (uint, uint, uint) numbers, out bool preview)
        {
            var parts = value.Trim().TrimStart('v').Split('+', 2)[0].Split('-', 2);
            preview = parts.Length > 1;
            var core = parts[0].Split('.');
            numbers = default;
            return (!preview || parts[1].Length > 0) && core.Length == 3 &&
                uint.TryParse(core[0], NumberStyles.None, CultureInfo.InvariantCulture, out numbers.Item1) &&
                uint.TryParse(core[1], NumberStyles.None, CultureInfo.InvariantCulture, out numbers.Item2) &&
                uint.TryParse(core[2], NumberStyles.None, CultureInfo.InvariantCulture, out numbers.Item3);
        }
    }

    public async ValueTask DisposeAsync()
    {
        host.VersionCheckRequested -= Refresh;
        if (pending != null) await pending;
        client.Dispose();
    }
}
