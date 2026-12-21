using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;
using Microsoft.AspNetCore.Http;

namespace Tcode.Host.Web;

internal sealed class BrowserAssets
{
    private static readonly Dictionary<string, string> Types = new(StringComparer.Ordinal)
    {
        [".html"] = "text/html; charset=utf-8", [".css"] = "text/css", [".json"] = "application/json",
        [".js"] = "text/javascript", [".mjs"] = "text/javascript", [".wasm"] = "application/wasm",
        [".otf"] = "font/otf", [".ttf"] = "font/ttf", [".txt"] = "text/plain; charset=utf-8",
        [".png"] = "image/png", [".ico"] = "image/x-icon", [".dat"] = "application/octet-stream"
    };
    private readonly Dictionary<string, (string Path, string Type)> assets = new(StringComparer.Ordinal);
    private readonly string policy;

    internal BrowserAssets(string root)
    {
        if (!File.Exists(Path.Combine(root, "index.html")))
            throw new DirectoryNotFoundException("The Tcode browser bundle is missing. Publish src/Web into the application's wwwroot directory.");
        foreach (var path in Directory.EnumerateFiles(root, "*", new EnumerationOptions
        {
            RecurseSubdirectories = true, AttributesToSkip = FileAttributes.ReparsePoint, IgnoreInaccessible = false
        }))
        {
            if (!Types.TryGetValue(Path.GetExtension(path), out var type)) continue;
            var relative = "/" + Path.GetRelativePath(root, path).Replace(Path.DirectorySeparatorChar, '/');
            assets.Add(relative, (path, type));
        }
        var html = File.ReadAllText(assets["/index.html"].Path);
        var scripts = Regex.Matches(html, @"<script\b[^>]*>(.*?)</script>",
            RegexOptions.Singleline | RegexOptions.IgnoreCase, TimeSpan.FromSeconds(1));
        string hashes = string.Join(' ', scripts.Select(m => "'sha256-" +
            Convert.ToBase64String(SHA256.HashData(Encoding.UTF8.GetBytes(m.Groups[1].Value.ReplaceLineEndings("\n")))) + "'"));
        policy = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval' " + hashes +
            "; style-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' data: blob:; font-src 'self' data: blob:;" +
            " worker-src 'self' blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'";
    }

    internal async Task ServeAsync(HttpContext context, string path)
    {
        if (!assets.TryGetValue(path == "/" ? "/index.html" : path, out var asset))
        {
            context.Response.StatusCode = StatusCodes.Status404NotFound;
            return;
        }
        var response = context.Response;
        string selected = asset.Path;
        var accepts = context.Request.GetTypedHeaders().AcceptEncoding;
        foreach (var encoding in new[] { "br", "gzip" })
        {
            if (accepts?.Any(a => a.Value.Equals(encoding, StringComparison.OrdinalIgnoreCase) && a.Quality != 0) != true) continue;
            string compressed = selected + (encoding == "br" ? ".br" : ".gz");
            if (!File.Exists(compressed) || new FileInfo(compressed).LinkTarget != null) continue;
            selected = compressed;
            response.Headers.ContentEncoding = encoding;
            break;
        }
        var info = new FileInfo(selected);
        response.Headers.ContentSecurityPolicy = policy;
        response.ContentType = asset.Type;
        response.Headers.Vary = "Accept-Encoding";
        response.Headers.CacheControl = "private, no-cache";
        var etag = $"\"{info.Length:x}-{info.LastWriteTimeUtc.Ticks:x}\"";
        response.Headers.ETag = etag;
        if (context.Request.Headers.IfNoneMatch == etag)
        {
            response.StatusCode = StatusCodes.Status304NotModified;
            return;
        }
        response.ContentLength = info.Length;
        if (!HttpMethods.IsHead(context.Request.Method))
            await response.SendFileAsync(selected, context.RequestAborted);
    }
}
