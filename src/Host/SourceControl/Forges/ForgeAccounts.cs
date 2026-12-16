using System.Buffers.Binary;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;

namespace Tcode.Host.Forges;

internal sealed class ForgeAccounts(HostRuntime runtime, ForgeHttp http)
{
    private const string EmailKey = "@bitbucket-email";
    private const string VerifiedKey = "@source-control-verified";
    private readonly Dictionary<string, (DateTimeOffset Expires, ForgeCredential? Credential)> cliCache = [];
    private JsonNode? configuredHosts = runtime.Settings["source_control"]?["hosts"]?.DeepClone();
    private long generation;

    private static string StorageKey(string kind) => kind == "gitea" ? "@forgejo" : $"@{kind}";

    private static string? NotEmpty(string? input) => input?.Trim() is { Length: > 0 } value ? value : null;
    private static string? EnvironmentValue(string name) => NotEmpty(Environment.GetEnvironmentVariable(name));

    private static string? Tool(string kind) => kind switch
    {
        "github" => "gh", "forgejo" or "gitea" => "tea", "gitlab" => "glab", "azure" => "az", _ => null
    };

    private static string? EnvironmentHost(string kind)
    {
        string? value = kind switch
        {
            "github" => EnvironmentValue("GH_HOST"),
            "gitlab" => EnvironmentValue("GITLAB_HOST") ?? EnvironmentValue("GITLAB_URI") ?? EnvironmentValue("GL_HOST") ?? "gitlab.com",
            "gitea" or "forgejo" => EnvironmentValue("GITEA_INSTANCE_URL"),
            "azure" => EnvironmentValue("AZURE_DEVOPS_ORG"),
            _ => null
        };
        try { return value == null ? null : ForgeHosts.Normalize(value, kind); }
        catch (ProtocolException) { return null; }
    }

    private static string[] Variables(string host, string kind) => kind switch
    {
        "github" when host == "github.com" || host.EndsWith(".ghe.com", StringComparison.Ordinal) => ["GH_TOKEN", "GITHUB_TOKEN"],
        "bitbucket" when host == "bitbucket.org" => ["BITBUCKET_TOKEN"],
        _ when host != EnvironmentHost(kind) => [],
        "github" => ["GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN"],
        "gitlab" => ["GITLAB_TOKEN"],
        "gitea" or "forgejo" => ["GITEA_TOKEN"],
        "azure" => ["AZURE_DEVOPS_EXT_PAT"],
        _ => []
    };

    private static JsonObject SavedSource(string kind, string? email)
        => kind != "bitbucket" ? Wire.Tag("saved") : email == null ? Wire.Tag("saved_bearer")
            : new JsonObject { ["type"] = "saved_basic", ["email"] = email };

    private static JsonObject EnvSource(string name) => new() { ["type"] = "env", ["name"] = name };
    private static JsonObject CliSource(string tool) => new() { ["type"] = "cli", ["tool"] = tool };

    private static ForgeCredential? Saved(JsonObject secrets, string host, string kind)
    {
        if (NotEmpty(secrets[StorageKey(kind)].Field(host)) is not { } token) return null;
        string? email = kind == "bitbucket" ? NotEmpty(secrets[EmailKey].Field(host)) : null;
        return new(token, email, SavedSource(kind, email));
    }

    private static ForgeCredential? FromEnvironment(string host, string kind)
    {
        foreach (var name in Variables(host, kind))
            if (EnvironmentValue(name) is { } token)
                return new(token, kind == "bitbucket" ? EnvironmentValue("BITBUCKET_EMAIL") : null, EnvSource(name));
        return null;
    }

    internal static string Fingerprint(ForgeCredential credential)
    {
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        var bytes = Encoding.UTF8.GetBytes(credential.Token);
        Span<byte> length = stackalloc byte[sizeof(ulong)];
        BinaryPrimitives.WriteUInt64BigEndian(length, (ulong)bytes.Length);
        hash.AppendData(length);
        hash.AppendData(bytes);
        hash.AppendData(credential.Email == null ? [0] : [1]);
        if (credential.Email != null) hash.AppendData(Encoding.UTF8.GetBytes(credential.Email));
        return Convert.ToHexStringLower(hash.GetHashAndReset());
    }

    private static void Set(JsonObject secrets, string group, string name, string? value)
    {
        if (value != null)
        {
            secrets[group] ??= new JsonObject();
            secrets[group]![name] = value;
        }
        else if (secrets[group] is JsonObject items)
        {
            items.Remove(name);
            if (items.Count == 0) secrets.Remove(group);
        }
    }

    private static JsonObject? Verification(JsonObject secrets, string host, string kind, ForgeCredential? credential)
    {
        if (credential == null || secrets[VerifiedKey].Field($"{StorageKey(kind)}:{host}") is not { } raw) return null;
        var fingerprint = Fingerprint(credential);
        if (fingerprint == raw) return new JsonObject { ["verdict"] = "accepted" };
        try
        {
            if (raw.StartsWith('{') && JsonNode.Parse(raw) is JsonObject check && check.Field("fingerprint") == fingerprint)
                return check;
        }
        catch (JsonException) { }
        return null;
    }

    internal static void Store(JsonObject secrets, string host, string kind, string? token, string? email, JsonObject? accepted)
    {
        string name = StorageKey(kind);
        var old = Saved(secrets, host, kind);
        if (email != null && kind != "bitbucket") throw new ProtocolException("invalid_token", "This host takes no email.");
        if (token == null && email != null)
        {
            if (old?.Email == null) throw new ProtocolException("invalid_token", "No saved token to send with this email.");
            token = old.Token;
        }
        Set(secrets, name, host, token);
        Set(secrets, EmailKey, host, email);
        var key = $"{name}:{host}";
        if (accepted != null && Saved(secrets, host, kind) is { } credential)
        {
            var verification = new JsonObject
            {
                ["fingerprint"] = Fingerprint(credential), ["verdict"] = "accepted", ["login"] = accepted["account"].Field("login")
            };
            Set(secrets, VerifiedKey, key, verification.ToJsonString());
        }
        else if (old?.Token != token || old?.Email != email) Set(secrets, VerifiedKey, key, null);
    }

    private static string? LoginCommand(string tool, string host) => tool switch
    {
        "gh" or "glab" => $"{tool} auth login --hostname {host}", "tea" => "tea login add", "az" => "az login", _ => null
    };

    private async Task<CommandOutput?> CliAsync(string tool, string[] args, string? input, CancellationToken cancel)
    {
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        timeout.CancelAfter(TimeSpan.FromSeconds(12));
        Dictionary<string, string?> environment = new()
        {
            ["GH_TOKEN"] = null, ["GITHUB_TOKEN"] = null, ["GH_ENTERPRISE_TOKEN"] = null,
            ["GITHUB_ENTERPRISE_TOKEN"] = null, ["GITEA_TOKEN"] = null, ["GITEA_INSTANCE_URL"] = null,
            ["GITLAB_TOKEN"] = null, ["GITLAB_ACCESS_TOKEN"] = null, ["OAUTH_TOKEN"] = null,
            ["AZURE_DEVOPS_EXT_PAT"] = null, ["GH_PROMPT_DISABLED"] = "1", ["GH_DEBUG"] = null
        };
        try
        {
            return await SourceProcess.RunAsync(tool, runtime.DataDirectory, args, timeout.Token, environment,
                input == null ? null : Encoding.UTF8.GetBytes(input), 1024 * 1024);
        }
        catch (ProtocolException ex) when (ex.Code == "process_unavailable") { return null; }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested) { throw new ForgeFailure("deadline", $"{tool} timed out."); }
    }

    private async Task<ForgeCredential?> FromCliAsync(string host, string kind, CancellationToken cancel)
    {
        if (Tool(kind) is not { } tool) return null;
        var account = runtime.Settings["source_control"]?["hosts"]?[host].Field("account");
        var key = $"{tool}:{host}:{account}";
        if (cliCache.TryGetValue(key, out var previous) && previous.Expires > DateTimeOffset.UtcNow) return previous.Credential;
        string[] args = tool switch
        {
            "gh" => account == null ? ["auth", "token", "--hostname", host] : ["auth", "token", "--hostname", host, "--user", account],
            "tea" => ["login", "helper", "get"],
            "glab" => ["auth", "git-credential", "get"],
            "az" => ["account", "get-access-token", "--resource", "499b84ac-1321-427f-aa17-267ca6975798",
                "--query", "accessToken", "--output", "tsv"],
            _ => throw ForgeFailure.Unsupported()
        };
        string? input = null;
        if (tool is "tea" or "glab")
        {
            var parts = host.Split('/', 2);
            input = $"protocol=https\nhost={parts[0]}\n" + (parts.Length == 2 ? $"path={parts[1]}\n" : "") + "\n";
        }
        var response = await CliAsync(tool, args, input, cancel);
        var value = response is { ExitCode: 0, Truncated: false } ? NotEmpty(response.Line) : null;
        if (input != null) value = value?.Split('\n').FirstOrDefault(line => line.StartsWith("password=", StringComparison.Ordinal))?[9..].TrimEnd('\r');
        ForgeCredential? credential = string.IsNullOrEmpty(value) || value.Any(char.IsControl) ? null : new(value, null, CliSource(tool));
        cliCache[key] = (DateTimeOffset.UtcNow.AddSeconds(60), credential);
        return credential;
    }

    internal void SettingsChanged()
    {
        var current = runtime.Settings["source_control"]?["hosts"];
        if (JsonNode.DeepEquals(configuredHosts, current)) return;
        configuredHosts = current?.DeepClone();
        Forget();
    }

    private void Forget()
    {
        generation++;
        cliCache.Clear();
    }

    internal async Task<ForgeConnection> ConnectAsync(string host, CancellationToken cancel)
    {
        var kind = new ForgeHosts(runtime.Settings).RequireKind(host);
        var settings = runtime.Settings["source_control"]?["hosts"]?[host];
        if (!settings.Yes("enabled", true)) throw new ForgeFailure("host_disabled", "This source control host is disabled.");
        var credential = Saved(await runtime.ReadSecretsAsync(), host, kind) ?? FromEnvironment(host, kind)
            ?? await FromCliAsync(host, kind, cancel);
        if (credential == null && kind == "github") throw ForgeFailure.NoCredential();
        return new(http, host, kind, credential);
    }

    internal async Task<JsonObject> SaveAsync(HostCall call)
    {
        var name = call.Args.Required("host").Trim().ToLowerInvariant();
        var kind = new ForgeHosts(runtime.Settings).Kind(name)
            ?? throw new ProtocolException("unknown_host_kind", "Choose the source control host kind before giving it a token.");
        var email = NotEmpty(call.Args.Field("email"));
        var token = NotEmpty(call.Args.Field("token"));
        if (email != null && kind != "bitbucket" || email?.Any(char.IsControl) == true || token?.Any(char.IsControl) == true)
            throw new ProtocolException("invalid_token", "The source control credential is invalid.");
        JsonObject? check = null;
        if (call.Type == "verify_host_token")
        {
            if (token == null || token.Any(char.IsControl)) throw new ProtocolException("invalid_token", "The token is empty or invalid.");
            var credential = new ForgeCredential(token, email, SavedSource(kind, email));
            check = await IdentifyAsync(new(http, name, kind, credential), call.Cancel);
            if (check.Field("type") != "accepted") return Wire.Tag("token_check", check);
        }
        try { await runtime.UpdateSecretsAsync(secrets => Store(secrets, name, kind, token, email, check)); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or JsonException)
        {
            throw new ProtocolException("settings_write_failed", "Could not save source control settings.");
        }
        Forget();
        await RefreshAsync(false, call.Cancel);
        return check == null ? Wire.Unit() : Wire.Tag("token_check", check);
    }

    private static async Task<JsonObject> IdentifyAsync(ForgeConnection service, CancellationToken cancel)
    {
        int? status = null;
        try
        {
            var path = service.Kind == "azure" ? "/_apis/connectionData?api-version=7.1" : "/user";
            var response = await service.SendAsync(HttpMethod.Get, path, cancel);
            status = response.Status;
            if (status == 403 && service.Kind is "forgejo" or "gitea")
            {
                var message = response.Json().Text("message");
                var start = message.IndexOf('[');
                if (message.Contains("scope", StringComparison.OrdinalIgnoreCase) && start >= 0 && message.IndexOf(']', start) > start)
                    return new JsonObject
                    {
                        ["type"] = "missing_scopes",
                        ["scopes"] = Strings(message[(start + 1)..message.IndexOf(']', start)].Split([',', ' '], StringSplitOptions.RemoveEmptyEntries))
                    };
            }
            if (status is 401 or 403 && service.Kind == "bitbucket" && service.Authorization?.Scheme == "Bearer")
                return Wire.Tag("unconfirmed");
            if (status is 401 or 403 || service.Kind == "azure" && status is 203 or (>= 300 and < 400))
                return new JsonObject { ["type"] = "rejected", ["status"] = status == 403 ? 403 : 401 };
            var identity = response.Check(false).Json();
            var missing = new List<string>();
            if (service.Kind == "github" && response.Header("X-OAuth-Scopes") is { } granted)
            {
                var scopes = granted.Split(',', StringSplitOptions.TrimEntries).ToHashSet();
                if (!scopes.Contains("repo")) missing.Add("repo");
                if (!scopes.Overlaps(["read:org", "write:org", "admin:org"])) missing.Add("read:org");
            }
            if (service.Kind == "gitlab")
            {
                var scopes = await service.SendAsync(HttpMethod.Get, "/personal_access_tokens/self", cancel);
                if (scopes.Status == 200 && scopes.Json()["scopes"] is JsonArray values && !values.Any(v => (string?)v == "api"))
                    missing.Add("api");
            }
            if (missing.Count != 0) return new JsonObject { ["type"] = "missing_scopes", ["scopes"] = Strings(missing) };
            var (login, name) = service.Kind switch
            {
                "gitlab" => (identity.Field("username"), identity.Field("name")),
                "bitbucket" => (identity.Field("nickname"), identity.Field("display_name")),
                "azure" => (identity["authenticatedUser"]?["properties"]?["Account"].Field("$value"),
                    identity["authenticatedUser"].Field("providerDisplayName")),
                "forgejo" or "gitea" => (identity.Field("login"), identity.Field("full_name")),
                _ => (identity.Field("login"), identity.Field("name"))
            };
            if (login == null && (service.Kind != "azure" || identity["authenticatedUser"].Field("id") == null))
                return new JsonObject { ["type"] = "unreadable", ["status"] = status, ["error"] = "The account is missing." };
            return new JsonObject
            {
                ["type"] = "accepted", ["account"] = login == null ? null : new JsonObject { ["login"] = login, ["name"] = name }
            };
        }
        catch (ForgeFailure)
        {
            if (status is >= 200 and < 300)
                return new JsonObject { ["type"] = "unreadable", ["status"] = status, ["error"] = "Could not read the account." };
            return new JsonObject { ["type"] = "unreachable", ["status"] = status };
        }
    }

    private static string TokenUrl(string host, string kind) => kind switch
    {
        "github" => $"https://{host}/settings/tokens/new?scopes=repo,read:org&description=Tcode",
        "forgejo" or "gitea" => $"https://{host}/user/settings/applications",
        "gitlab" => $"https://{host}/-/user_settings/personal_access_tokens?name=Tcode&scopes=api",
        "azure" => $"https://{host}/_usersSettings/tokens",
        "bitbucket" => "https://id.atlassian.com/manage-profile/security/api-tokens",
        _ => throw ForgeFailure.Unsupported()
    };

    private static string[] Scopes(string kind) => kind switch
    {
        "github" => ["repo", "read:org"],
        "forgejo" or "gitea" => ["write:repository", "write:issue", "read:user"],
        "gitlab" => ["api"],
        "azure" => ["Code (Read & write)", "Pull Request Threads (Read & manage)"],
        _ => []
    };

    private async Task<JsonObject> StatusAsync(string host, string kind, JsonObject? config, JsonObject secrets,
        JsonObject? logins, bool identify, CancellationToken cancel)
    {
        var tool = Tool(kind);
        var stored = Saved(secrets, host, kind);
        var credential = stored ?? FromEnvironment(host, kind);
        var verified = Verification(secrets, host, kind, stored);
        var enabled = config.Yes("enabled", true);
        var order = new JsonArray(SavedSource(kind, stored?.Email));
        foreach (var name in Variables(host, kind)) order.Add(EnvSource(name));
        if (tool != null) order.Add(CliSource(tool));
        var login = verified.Field("login");
        JsonObject? problem = null;
        if (identify && enabled && credential == null && tool != null)
        {
            try { credential = await FromCliAsync(host, kind, cancel); }
            catch (ForgeFailure error) { problem = new() { ["type"] = "cli_failed", ["tool"] = tool, ["error"] = error.Message }; }
        }
        if (enabled && credential != null && identify)
        {
            var check = await IdentifyAsync(new(http, host, kind, credential), cancel);
            if (check.Field("type") == "accepted")
            {
                login = check["account"].Field("login");
                if (stored != null) await RememberCheckAsync(host, kind, stored, login, null);
            }
            else if (check.Field("type") == "rejected")
            {
                var status = check.CountValue("status") ?? 401;
                login = null;
                problem = new() { ["type"] = "rejected", ["status"] = status, ["at"] = Wire.Now / 1000 };
                if (stored != null) await RememberCheckAsync(host, kind, stored, null, status);
            }
            else problem = Wire.Tag("unverified");
        }
        else if (enabled && verified.Field("verdict") == "rejected")
            problem = new() { ["type"] = "rejected", ["status"] = verified.CountValue("status"), ["at"] = verified.CountValue("at") };
        else if (enabled && credential == null && tool != null && identify)
            problem ??= new() { ["type"] = "not_signed_in", ["tool"] = tool, ["command"] = LoginCommand(tool, host) };
        else if (enabled && credential == null)
            problem = new() { ["type"] = "no_credential", ["tools_missing"] = new JsonArray() };
        else if (enabled && verified == null) problem = Wire.Tag("unverified");
        var selected = config.Field("account");
        var names = logins?[host].Rows().Select(account => account.Field("login")).OfType<string>() ?? [];
        return new JsonObject
        {
            ["kind"] = kind, ["added"] = config != null, ["token_set"] = stored != null,
            ["source"] = credential?.Source.DeepClone(), ["accounts"] = Strings(names.Distinct()),
            ["env_overrides_account"] = selected != null && credential?.Source.Field("type") == "env",
            ["order"] = order, ["problem"] = problem, ["token_url"] = TokenUrl(host, kind),
            ["access_token_url"] = kind == "bitbucket" ? "https://support.atlassian.com/bitbucket-cloud/docs/access-tokens/" : null,
            ["token_scopes"] = Strings(Scopes(kind)), ["login"] = login
        };
    }

    private async Task RememberCheckAsync(string host, string kind, ForgeCredential saved, string? login, long? rejected)
    {
        await runtime.UpdateSecretsAsync(secrets =>
        {
            if (Saved(secrets, host, kind) is not { } current || current.Token != saved.Token || current.Email != saved.Email) return;
            var check = new JsonObject { ["fingerprint"] = Fingerprint(saved) };
            if (rejected == null)
            {
                check["verdict"] = "accepted";
                check["login"] = login;
            }
            else
            {
                check["verdict"] = "rejected";
                check["status"] = rejected;
                check["at"] = Wire.Now / 1000;
            }
            Set(secrets, VerifiedKey, $"{StorageKey(kind)}:{host}", check.ToJsonString());
        });
    }

    internal async Task<JsonObject> RefreshAsync(bool identify, CancellationToken cancel)
    {
        var refresh = ++generation;
        if (identify) cliCache.Clear();
        var hosts = new ForgeHosts(runtime.Settings);
        var configured = runtime.Settings["source_control"]?["hosts"]?.DeepClone().AsObject() ?? [];
        var candidates = configured.Select(item => item.Key).ToHashSet(StringComparer.Ordinal);
        candidates.Add("github.com");
        var secrets = await runtime.ReadSecretsAsync();
        foreach (var kind in new[] { "github", "gitlab", "gitea", "azure", "bitbucket" })
        {
            if (secrets[StorageKey(kind)] is JsonObject set)
                foreach (var item in set) candidates.Add(item.Key);
            var name = kind == "bitbucket" ? "bitbucket.org" : EnvironmentHost(kind);
            if (name != null && FromEnvironment(name, kind) != null) candidates.Add(name);
        }
        JsonObject? logins = null;
        if (identify)
        {
            try
            {
                if (await CliAsync("gh", ["auth", "status", "--json", "hosts"], null, cancel) is { Truncated: false } result &&
                    JsonNode.Parse(result.Data)?["hosts"] is JsonObject listing)
                {
                    logins = listing;
                    foreach (var pair in listing)
                        if (hosts.Kind(pair.Key) == "github") candidates.Add(pair.Key);
                }
            }
            catch (Exception error) when (error is ForgeFailure or JsonException) { }
        }
        var statuses = new JsonObject();
        foreach (var name in candidates.Order(StringComparer.Ordinal))
        {
            if (generation != refresh) return Wire.Unit();
            if (hosts.Kind(name) is not { } kind) continue;
            statuses[name] = await StatusAsync(name, kind, configured[name] as JsonObject, secrets, logins, identify, cancel);
        }
        if (generation == refresh)
        {
            runtime.Settings["source_control"] ??= new JsonObject();
            runtime.Settings["source_control"]!["status"] = statuses;
            runtime.Invalidate("settings");
        }
        return Wire.Unit();
    }
}
