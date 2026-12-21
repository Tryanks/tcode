using System.Net.Http.Headers;
using System.Text.Json.Nodes;
using Meziantou.Framework.Imaging;

namespace Tcode.Host.Forges;

internal static class ForgeMedia
{
    private const int MediaLimit = 12 * 1024 * 1024 - 4096;

    internal static Uri? Target(ForgeConnection api, PullKey key, string value)
    {
        if (key.Host != api.Host || !Uri.TryCreate(value, UriKind.Absolute, out var uri) || uri.Scheme != "https" ||
            uri.UserInfo.Length != 0 || value.Contains('\\') || value.Any(char.IsControl)) return null;
        if (api.Kind == "github") return GitHubTarget(uri);
        var address = new Uri($"https://{api.Host}/");
        if (uri.Authority != address.Authority) return null;
        var path = uri.AbsolutePath.ToLowerInvariant();
        if (path.Contains("%2f", StringComparison.Ordinal) || path.Contains("%5c", StringComparison.Ordinal)) return null;
        var mount = address.AbsolutePath.ToLowerInvariant();
        if (mount.Length > 1 && path.StartsWith(mount, StringComparison.Ordinal)) path = path[(mount.Length - 1)..];
        else if (api.Kind == "azure") return null;
        bool Below(string root) => path.StartsWith(root, StringComparison.Ordinal);
        var match = api.Kind switch
        {
            "gitlab" => Below("/uploads/") || Below($"/{key.Repository}/uploads/"),
            "forgejo" or "gitea" => Below("/attachments/") || Below("/avatars/") || Below($"/{key.Repository}/attachments/"),
            "bitbucket" => Below("/repo/") || Below($"/{key.Repository}/"),
            "azure" => path.Contains("/_apis/git/repositories/", StringComparison.Ordinal) && path.Contains("/attachments/", StringComparison.Ordinal),
            _ => false
        };
        return match ? uri : null;
    }

    private static Uri? GitHubTarget(Uri uri)
    {
        if (!uri.IsDefaultPort) return null;
        if (uri.Host is "user-images.githubusercontent.com" or "private-user-images.githubusercontent.com" or "camo.githubusercontent.com"
            or "avatars.githubusercontent.com" or "raw.githubusercontent.com" or "media.githubusercontent.com") return uri;
        if (uri.Host is not ("github.com" or "www.github.com")) return null;
        var parts = uri.AbsolutePath.TrimStart('/').Split('/');
        static bool Token(string input) => input.Length > 0 && input.All(ch => char.IsAsciiLetterOrDigit(ch) || ch is '-' or '_');
        if (parts is ["user-attachments", "assets", var id] && Token(id) ||
            parts is [var org, var project, "assets", var number, var hash] && org != "" && project != "" &&
            number.Length > 0 && number.All(char.IsAsciiDigit) && Token(hash))
            return new Uri($"https://github.com{uri.AbsolutePath}");
        if (parts is [var owner, var repo, "raw" or "blob", { Length: > 0 }, ..] && owner != "" && repo != "")
            return new Uri($"https://raw.githubusercontent.com/{owner}/{repo}/{string.Join('/', parts[3..])}");
        return null;
    }

    private static bool AttachAccount(ForgeConnection api, Uri uri) =>
        api.Kind == "github"
            ? api.Host == "github.com" && uri.IsDefaultPort && uri.Host is "github.com" or "raw.githubusercontent.com" or "media.githubusercontent.com"
            : uri.AbsoluteUri.StartsWith($"https://{api.Host}/", StringComparison.OrdinalIgnoreCase);

    private static Uri? Redirect(ForgeConnection api, PullKey key, Uri redirect)
    {
        if (Target(api, key, redirect.AbsoluteUri) is { } target) return target;
        if (redirect.Scheme != "https" || redirect.UserInfo.Length != 0 || !redirect.IsDefaultPort) return null;
        return api.Kind switch
        {
            "github" when redirect.Host is "objects.githubusercontent.com" or "github-production-user-asset-6210df.s3.amazonaws.com" => redirect,
            "bitbucket" when redirect.Host is "api.bitbucket.org" or "avatar-management--avatars.us-west-2.prod.public.atl-paas.net"
                or "secure.gravatar.com" => redirect,
            "azure" when redirect.Host.EndsWith(".vsassets.io", StringComparison.Ordinal) => redirect,
            _ => null
        };
    }

    internal static string? Mime(string? raw, string path)
    {
        var type = raw?.Split(';')[0].Trim().ToLowerInvariant();
        if (type?.Split('/') is ["image" or "video" or "audio", { Length: > 0 and <= 128 } subtype] &&
            subtype.All(ch => char.IsAsciiLetterOrDigit(ch) || "!#$&^.+-_".Contains(ch))) return type;
        return Path.GetExtension(path).ToLowerInvariant() switch
        {
            ".png" => "image/png", ".jpg" or ".jpeg" => "image/jpeg", ".gif" => "image/gif",
            ".webp" => "image/webp", ".svg" => "image/svg+xml", ".bmp" => "image/bmp",
            ".ico" => "image/x-icon", ".tiff" or ".tif" => "image/tiff", ".mp4" or ".m4v" => "video/mp4",
            ".mov" => "video/quicktime", ".webm" => "video/webm", ".mp3" => "audio/mpeg",
            ".m4a" => "audio/mp4", ".wav" => "audio/wav", ".ogg" => "audio/ogg", _ => null
        };
    }

    internal static async Task<JsonObject> LoadAsync(ForgeConnection api, PullKey key, Uri source, string? validator, CancellationToken cancel)
    {
        var uri = source;
        var headers = new Dictionary<string, string>();
        if (!string.IsNullOrEmpty(validator))
        {
            if (validator.Length > 1024 || validator.Any(char.IsControl)) throw ForgeFailure.Invalid();
            if (EntityTagHeaderValue.TryParse(validator, out var tag)) headers["If-None-Match"] = tag.ToString();
            else if (DateTimeOffset.TryParse(validator, out var stamp)) headers["If-Modified-Since"] = stamp.ToString("R");
            else throw ForgeFailure.Invalid("Invalid media validator.");
        }
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        deadline.CancelAfter(TimeSpan.FromSeconds(30));
        for (int hop = 0; hop <= 3; hop++)
        {
            var auth = AttachAccount(api, source) && AttachAccount(api, uri) ? api.Authorization : null;
            string? MediaType(string? type) => Mime(type, uri.AbsolutePath) ?? Mime(null, source.AbsolutePath);
            ForgeResponse reply;
            try
            {
                reply = await api.Http.SendAsync(HttpMethod.Get, uri, auth, api.Kind, deadline.Token,
                    accept: "*/*", limit: MediaLimit, headers: headers, readBody: (status, info) =>
                        status is >= 200 and < 300 && MediaType(info.GetValueOrDefault("Content-Type"))?.StartsWith("image/", StringComparison.Ordinal) == true);
            }
            catch (OperationCanceledException) when (!cancel.IsCancellationRequested)
            {
                throw new ForgeFailure("deadline", "Loading media timed out.");
            }
            var expires = Wire.Now / 1000 + 3600;
            if (reply.Status == 304) return Wire.Tag("not_modified", new JsonObject { ["expires_at"] = expires });
            if (reply.Status is >= 300 and < 400)
            {
                if (reply.Header("Location") is not { } next || !Uri.TryCreate(uri, next, out var redirect)
                    || Redirect(api, key, redirect) is not { } target) return Wire.Tag("unsupported");
                uri = target;
                continue;
            }
            reply.Check(false);
            var mime = MediaType(reply.Header("Content-Type"));
            if (mime == null) return Wire.Tag("unsupported");
            if (!mime.StartsWith("image/", StringComparison.Ordinal)) return Wire.Tag("external", new JsonObject { ["mime"] = mime });
            try
            {
                if (mime != "image/svg+xml")
                {
                    var info = Image.Identify(reply.Data);
                    if ((long)info.Width * info.Height > 134217728) throw new ForgeFailure("too_large", "The image is too large.");
                }
            }
            catch (ImageException) { return Wire.Tag("unsupported"); }
            var nextValidator = reply.Header("ETag") ?? reply.Header("Last-Modified");
            return Wire.Tag("image", new JsonObject
            {
                ["bytes"] = Convert.ToBase64String(reply.Data), ["mime"] = mime,
                ["validator"] = nextValidator?.Length <= 1024 ? nextValidator : null, ["expires_at"] = expires
            });
        }
        return Wire.Tag("unsupported");
    }
}
