using System.Globalization;
using System.Net;
using System.Net.Http.Headers;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Tcode.Host.Forges;

internal sealed class ForgeFailure(string reason, string message, int? status = null, long? retryAt = null,
    bool uncertain = false) : Exception(message)
{
    internal string Reason { get; } = reason;
    internal int? Status { get; } = status;
    internal long? RetryAt { get; } = retryAt;
    internal bool Uncertain { get; } = uncertain;

    internal ProtocolException ReadError() => new("pull_request_" + (Reason switch
    {
        "host_disabled" or "no_credential" or "rate_limited" or "not_found" or "too_large" or "unsupported_media"
            or "deadline" or "head_changed" or "not_in_diff" => Reason,
        "invalid" or "foreign_subject" => "invalid_read",
        _ => "failed"
    }), Message);

    internal JsonObject ActionError() => Uncertain ? Wire.Tag("uncertain") : Reason switch
    {
        "rate_limited" => Reject("rate_limited", new JsonObject { ["retry_at"] = RetryAt }),
        "refused" => Reject("refused", new JsonObject { ["messages"] = new JsonArray(Message) }),
        "host_disabled" or "no_credential" or "not_found" or "unsupported" or "foreign_subject" or "invalid"
            or "not_linked" or "stack_changed" or "stack_unknown" or "operation_running" or "merge_running"
            or "no_git_identity" => Reject(Reason),
        _ => Reject("failed")
    };

    internal static JsonObject Reject(string reason, JsonObject? data = null)
        => Wire.Tag("rejected", data == null ? Wire.Tag(reason) : Wire.Tag(reason, data));

    internal static ForgeFailure Invalid(string message = "Invalid source control request.") => new("invalid", message);
    internal static ForgeFailure Foreign() => new("foreign_subject", "This item is not part of the linked pull request.");
    internal static ForgeFailure Unsupported() => new("unsupported", "This operation is not supported by this host.");
    internal static ForgeFailure NoCredential() => new("no_credential", "Sign in to this source control host.");
}

internal sealed class ForgeCredential(string token, string? email, JsonObject source)
{
    internal string Token => token;
    internal string? Email => email;
    internal JsonObject Source => source;

    internal AuthenticationHeaderValue Header(string kind)
    {
        if (token.Any(char.IsControl) || email?.Any(char.IsControl) == true) throw ForgeFailure.NoCredential();
        if (kind == "azure" && (string?)source["type"] != "cli" || kind == "bitbucket" && email != null)
            return new("Basic", Convert.ToBase64String(Encoding.UTF8.GetBytes($"{email}:{token}")));
        return new(kind is "forgejo" or "gitea" ? "token" : "Bearer", token);
    }
}

internal sealed record ForgeResponse(int Status, byte[] Data, Dictionary<string, string> Headers)
{
    internal string? Header(string field) => Headers.GetValueOrDefault(field);
    internal string Text => Encoding.UTF8.GetString(Data);
    internal JsonNode Json()
    {
        if (Data.Length == 0) return new JsonObject();
        try { return JsonNode.Parse(Data) ?? new JsonObject(); }
        catch (JsonException) { throw new ForgeFailure("failed", "The source control host did not return JSON.", Status); }
    }

    internal ForgeResponse Check(bool write)
    {
        if (Status is >= 200 and < 300 and not 203) return this;
        if (Status == 429 || Status == 403 && (Header("Retry-After") != null || Header("X-RateLimit-Remaining") == "0"))
        {
            var now = Wire.Now / 1000;
            var wait = long.TryParse(Header("Retry-After"), out var delay) ? now + delay :
                long.TryParse(Header("X-RateLimit-Reset"), out var reset) ? reset : now + 60;
            throw new ForgeFailure("rate_limited", "The source control host asked to delay the next request.", Status,
                Math.Max(now + 1, wait));
        }
        throw Status switch
        {
            401 or 203 => new ForgeFailure("no_credential", "The source control host rejected the credentials.", Status),
            404 => new ForgeFailure("not_found", "The requested source control item was not found.", Status),
            413 => new ForgeFailure("too_large", "The requested source control data is too large.", Status),
            403 or 409 or 422 or 400 or 405 or 412 => new ForgeFailure("refused",
                $"The source control host refused the operation (HTTP {Status}).", Status),
            _ => new ForgeFailure("failed", $"The source control request failed (HTTP {Status}).", Status,
                uncertain: write && Status >= 500)
        };
    }
}

internal sealed class ForgeHttp : IDisposable
{
    private readonly HttpClient client = new(new HttpClientHandler
    {
        AllowAutoRedirect = false,
        UseCookies = false,
        AutomaticDecompression = DecompressionMethods.GZip | DecompressionMethods.Deflate | DecompressionMethods.Brotli
    }) { Timeout = Timeout.InfiniteTimeSpan };

    internal static string Root(string kind, string host) => kind switch
    {
        "github" when host == "github.com" || host.EndsWith(".ghe.com", StringComparison.Ordinal) => $"https://api.{host}",
        "github" => $"https://{host}/api/v3",
        "forgejo" or "gitea" => $"https://{host}/api/v1",
        "gitlab" => $"https://{host}/api/v4",
        "bitbucket" => "https://api.bitbucket.org/2.0",
        "azure" => $"https://{host}",
        _ => throw ForgeFailure.Unsupported()
    };

    internal async Task<ForgeResponse> SendAsync(HttpMethod method, Uri uri, AuthenticationHeaderValue? auth, string kind,
        CancellationToken cancel, JsonNode? body = null, bool write = false, string accept = "application/json",
        int limit = 16 * 1024 * 1024, Dictionary<string, string>? headers = null,
        Func<int, Dictionary<string, string>, bool>? readBody = null)
    {
        if (uri.Scheme != Uri.UriSchemeHttps || uri.UserInfo.Length != 0) throw ForgeFailure.Invalid("Expected an HTTPS URL.");
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        deadline.CancelAfter(TimeSpan.FromSeconds(write ? 60 : 30));
        using var request = new HttpRequestMessage(method, uri);
        request.Headers.UserAgent.ParseAdd("Tcode/1.0");
        request.Headers.Accept.ParseAdd(accept);
        request.Headers.Authorization = auth;
        if (kind == "azure") request.Headers.Add("X-TFS-FedAuthRedirect", "Suppress");
        if (headers != null)
            foreach (var (name, value) in headers) request.Headers.Add(name, value);
        if (body != null) request.Content = new StringContent(body.ToJsonString(), Encoding.UTF8, "application/json");
        try
        {
            using var response = await client.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, deadline.Token);
            var metadata = response.Headers.Concat(response.Content.Headers)
                .ToDictionary(header => header.Key, header => string.Join(", ", header.Value), StringComparer.OrdinalIgnoreCase);
            if (readBody != null && !readBody((int)response.StatusCode, metadata))
                return new((int)response.StatusCode, [], metadata);
            if (response.Content.Headers.ContentLength > limit)
                throw new ForgeFailure("too_large", "The response exceeds the size limit.", (int)response.StatusCode, uncertain: write);
            await using var input = await response.Content.ReadAsStreamAsync(deadline.Token);
            var buffer = new byte[32768];
            using var data = new MemoryStream();
            while (await input.ReadAsync(buffer, deadline.Token) is int n && n > 0)
            {
                if (data.Length + n > limit)
                    throw new ForgeFailure("too_large", "The response exceeds the size limit.", (int)response.StatusCode, uncertain: write);
                data.Write(buffer, 0, n);
            }
            return new((int)response.StatusCode, data.ToArray(), metadata);
        }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested)
        {
            throw new ForgeFailure("deadline", "The source control request timed out.", uncertain: write);
        }
        catch (Exception ex) when (ex is HttpRequestException or IOException)
        {
            throw new ForgeFailure("failed", "The source control host could not be reached.", uncertain: write);
        }
    }

    public void Dispose() => client.Dispose();
}

internal sealed class ForgeConnection(ForgeHttp http, string host, string kind, ForgeCredential? credential)
{
    internal ForgeHttp Http => http;
    internal string Host => host;
    internal string Kind => kind;
    internal string Root { get; } = ForgeHttp.Root(kind, host);
    internal AuthenticationHeaderValue? Authorization => credential?.Header(kind);

    internal string AccountId(string? viewer)
    {
        static string Digest(string text) => Convert.ToHexStringLower(System.Security.Cryptography.SHA256.HashData(Encoding.UTF8.GetBytes(text)));
        if (kind == "github" && credential != null) return Digest($"{host}:{Digest(credential.Token)}")[..16];
        if (kind == "bitbucket" && viewer == null && Authorization is { } header) return $"{host}:token:{Digest(header.ToString())[..16]}";
        return $"{host}:{viewer ?? "anonymous"}";
    }

    internal string PagePath(string url)
    {
        if (url.Contains('\\') || !Uri.TryCreate(url, UriKind.Absolute, out var uri) || uri.UserInfo.Length != 0 ||
            uri.Fragment.Length != 0 || !uri.AbsoluteUri.StartsWith(Root + "/", StringComparison.Ordinal))
            throw ForgeFailure.Invalid("The page is outside this source control API.");
        return uri.AbsoluteUri[Root.Length..];
    }

    internal async Task<ForgeResponse> SendAsync(HttpMethod method, string path, CancellationToken cancel, JsonNode? body = null,
        bool? mutation = null, string accept = "application/json", int limit = 16 * 1024 * 1024, Dictionary<string, string>? headers = null)
    {
        bool write = mutation ?? method != HttpMethod.Get;
        if (write && credential == null) throw ForgeFailure.NoCredential();
        string root = Root;
        if (path == "/graphql" && kind == "github" && Root.EndsWith("/api/v3", StringComparison.Ordinal)) root = Root[..^3];
        if (path == "/graphql" && kind == "gitlab") root = Root[..^3];
        if (!path.StartsWith('/') || path.Contains('\\') ||
            !Uri.TryCreate(root + path, UriKind.Absolute, out var uri) || !uri.AbsoluteUri.StartsWith(root + "/", StringComparison.OrdinalIgnoreCase))
            throw ForgeFailure.Invalid("Invalid source control service URL.");
        for (var hop = 0; ; hop++)
        {
            var response = await http.SendAsync(method, uri, Authorization, kind, cancel, body, write, accept, limit, headers);
            if (kind != "bitbucket" || method != HttpMethod.Get || hop >= 3 ||
                response.Status is not (301 or 302 or 303 or 307 or 308) || response.Header("Location") is not { } next)
                return response;
            if (!Uri.TryCreate(uri, next, out var target)) throw ForgeFailure.Invalid("Invalid source control redirect.");
            PagePath(target.AbsoluteUri);
            uri = target;
        }
    }

    internal async Task<JsonNode> GetAsync(string path, CancellationToken cancel)
        => (await SendAsync(HttpMethod.Get, path, cancel)).Check(false).Json();

    internal async Task<JsonNode> WriteAsync(HttpMethod method, string path, JsonNode? body, CancellationToken cancel)
    {
        var answer = (await SendAsync(method, path, cancel, body)).Check(true);
        try { return answer.Json(); }
        catch (ForgeFailure) { throw new ForgeFailure("failed", "The write could not be confirmed.", uncertain: true); }
    }
}

internal static class ForgeJson
{
    internal static string? Field(this JsonNode? value, string field)
        => value is JsonObject obj && obj[field] is JsonValue scalar ? scalar.ToString() : null;
    internal static string Text(this JsonNode? value, string field, string fallback = "") => value.Field(field) ?? fallback;
    internal static string Identity(this JsonNode? value, string field = "id")
        => value.Field(field) is { Length: > 0 } id ? id : throw new ForgeFailure("failed", "Missing source control identifier.");
    internal static long? CountValue(this JsonNode? value, string field)
        => long.TryParse(value.Field(field), NumberStyles.Integer, CultureInfo.InvariantCulture, out var n) ? n : null;
    internal static bool Yes(this JsonNode? value, string field, bool fallback = false)
        => bool.TryParse(value.Field(field), out var b) ? b : fallback;
    internal static IEnumerable<JsonObject> Rows(this JsonNode? list) => list is JsonArray items ? items.OfType<JsonObject>() : [];
    internal static JsonArray Strings(IEnumerable<string> values)
        => new(values.Select(value => (JsonNode?)value).ToArray());
    internal static JsonArray Items(IEnumerable<JsonObject> values)
        => new(values.Select(value => value.Parent == null ? value : value.DeepClone()).ToArray());
    internal static string Escape(string value)
    {
        if (value is "." or ".." || value.Any(char.IsControl)) throw ForgeFailure.Invalid("Invalid URL component.");
        return Uri.EscapeDataString(value);
    }
    internal static string Route(string value) => string.Join('/', value.Split('/').Select(Escape));
}
