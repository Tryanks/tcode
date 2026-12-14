using System.Net.Http.Headers;
using System.Text.Json.Nodes;
using Meziantou.Framework.Imaging;

namespace Tcode.Host.Forges;

internal static class ForgeMedia
{
    private static bool PublicGitHub(string domain) => domain is "user-images.githubusercontent.com"
        or "private-user-images.githubusercontent.com" or "camo.githubusercontent.com"
        or "avatars.githubusercontent.com" or "objects.githubusercontent.com"
        or "github-production-user-asset-6210df.s3.amazonaws.com";

    internal static Uri? Target(ForgeConnection api, string value)
    {
        if (!Uri.TryCreate(value, UriKind.Absolute, out var uri) || uri.Scheme != "https" || uri.UserInfo.Length != 0
            || value.Contains('\\')) return null;
        if (api.Kind == "github" && api.Host == "github.com")
        {
            if (!uri.IsDefaultPort) return null;
            if (PublicGitHub(uri.Host) || uri.Host is "raw.githubusercontent.com" or "media.githubusercontent.com") return uri;
            if (uri.Host is not ("github.com" or "www.github.com")) return null;
            var parts = uri.AbsolutePath.TrimStart('/').Split('/');
            static bool Token(string input) => input.Length > 0 && input.All(ch => char.IsAsciiLetterOrDigit(ch) || ch is '-' or '_');
            if (parts is ["user-attachments", "assets", var id] && Token(id) ||
                parts is [_, _, "assets", var number, var hash] && ulong.TryParse(number, out _) && Token(hash))
                return new Uri($"https://github.com{uri.AbsolutePath}");
            if (parts is [var owner, var repo, "raw" or "blob", _, ..] && owner != "" && repo != "")
                return new Uri($"https://raw.githubusercontent.com/{owner}/{repo}/{string.Join('/', parts[3..])}");
            return null;
        }
        if (InHost(api, uri)) return uri;
        if (api.Kind == "bitbucket" && uri.IsDefaultPort && uri.Host is "api.bitbucket.org" or "avatar-management--avatars.us-west-2.prod.public.atl-paas.net" or "secure.gravatar.com")
            return uri;
        return null;
    }

    private static bool InHost(ForgeConnection api, Uri uri) =>
        uri.AbsoluteUri.StartsWith($"https://{api.Host}/", StringComparison.OrdinalIgnoreCase);

    private static bool AttachAccount(ForgeConnection api, Uri uri) =>
        InHost(api, uri) || api.Host == "github.com" && uri.IsDefaultPort && uri.Host is "raw.githubusercontent.com" or "media.githubusercontent.com"
        || api.Kind == "bitbucket" && uri.IsDefaultPort && uri.Host == "api.bitbucket.org";

    private static string? Mime(string? raw, string path)
    {
        var type = raw?.Split(';')[0].Trim().ToLowerInvariant();
        if (type != null && (type.StartsWith("image/", StringComparison.Ordinal) ||
            type.StartsWith("video/", StringComparison.Ordinal) || type.StartsWith("audio/", StringComparison.Ordinal))) return type;
        return Path.GetExtension(path).ToLowerInvariant() switch
        {
            ".png" => "image/png", ".jpg" or ".jpeg" => "image/jpeg", ".gif" => "image/gif",
            ".webp" => "image/webp", ".svg" => "image/svg+xml", ".bmp" => "image/bmp",
            ".ico" => "image/x-icon", ".tiff" or ".tif" => "image/tiff", ".mp4" or ".m4v" => "video/mp4",
            ".mov" => "video/quicktime", ".webm" => "video/webm", ".mp3" => "audio/mpeg",
            ".m4a" => "audio/mp4", ".wav" => "audio/wav", ".ogg" => "audio/ogg", _ => null
        };
    }

    internal static async Task<JsonObject> LoadAsync(ForgeConnection api, string url, string? validator, CancellationToken cancel)
    {
        var uri = Target(api, url);
        if (uri == null) return Wire.Tag("unsupported");
        var headers = new Dictionary<string, string>();
        if (!string.IsNullOrEmpty(validator))
        {
            if (validator.Length > 1024 || validator.Any(char.IsControl)) throw ForgeFailure.Invalid();
            if (EntityTagHeaderValue.TryParse(validator, out var tag)) headers["If-None-Match"] = tag.ToString();
            else if (DateTimeOffset.TryParse(validator, out var stamp)) headers["If-Modified-Since"] = stamp.ToString("R");
            else throw ForgeFailure.Invalid("Invalid media validator.");
        }
        for (int hop = 0; hop <= 3; hop++)
        {
            var auth = AttachAccount(api, uri) ? api.Authorization : null;
            var reply = await api.Http.SendAsync(HttpMethod.Get, uri, auth, api.Kind, cancel,
                accept: "*/*", limit: 12 * 1024 * 1024 - 4096, headers: headers);
            var expires = Wire.Now / 1000 + 3600;
            if (reply.Status == 304) return Wire.Tag("not_modified", new JsonObject { ["expires_at"] = expires });
            if (reply.Status is >= 300 and < 400)
            {
                if (reply.Header("Location") is not { } next || !Uri.TryCreate(uri, next, out var redirect)
                    || Target(api, redirect.AbsoluteUri) is not { } target) return Wire.Tag("unsupported");
                uri = target;
                continue;
            }
            reply.Check(false);
            var mime = Mime(reply.Header("Content-Type"), uri.AbsolutePath);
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
            return Wire.Tag("image", new JsonObject
            {
                ["bytes"] = Convert.ToBase64String(reply.Data), ["mime"] = mime,
                ["validator"] = reply.Header("ETag") ?? reply.Header("Last-Modified"), ["expires_at"] = expires
            });
        }
        return Wire.Tag("unsupported");
    }
}
