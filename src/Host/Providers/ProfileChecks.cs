using System.Text.Json.Nodes;
using Tcode.Host.Providers;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host;

public sealed partial class ProviderModule
{
    private readonly Dictionary<string, CancellationTokenSource> statusChecks = [];

    private void RegisterProfileChecks()
    {
        host.Command("refresh_provider_status", call =>
        {
            CheckProfiles();
            return Wire.Unit();
        });
    }

    private void CheckProfiles()
    {
        foreach (var profile in profiles.All().Where(p => p.Kind != "acp").ToArray()) CheckProfile(profile);
        Publish();
    }

    private void CheckProfile(HarnessProfile profile)
    {
        if (stopping || host.Stopping.IsCancellationRequested || statusChecks.ContainsKey(profile.Id)) return;
        var stop = CancellationTokenSource.CreateLinkedTokenSource(host.Stopping);
        statusChecks[profile.Id] = stop;
        var status = snapshots.Object(profile.Id);
        if (status is null) snapshots[profile.Id] = status = AccountStatus.Empty();
        status["checking"] = true;
        Run(InspectAsync(profile, stop));
    }

    private async Task InspectAsync(HarnessProfile profile, CancellationTokenSource stop)
    {
        HarnessCommand? command = null;
        string? binary = null;
        var timeout = stop.Token;
        JsonObject status;
        try
        {
            await Task.Yield();
            stop.CancelAfter(TimeSpan.FromSeconds(45));
            using var scratch = new ProbeFolder();
            command = await profiles.CommandAsync(profile, scratch.Path);
            binary = command.Resolve();
            if (binary is null) status = AccountStatus.Failure(null, null);
            else
            {
                var run = await command.Append("--version").RunAsync(timeout, 12);
                string version = run.Output.Trim();
                if (run.Code != 0 || version.Length == 0)
                {
                    var message = run.Error.Trim() is { Length: > 0 } error ? error : version;
                    if (run.Code != 0) message = $"Exit status {run.Code}. {message}".Trim();
                    status = AccountStatus.Failure(binary, command.Redact(message));
                }
                else
                {
                    JsonObject? auth;
                    try { auth = await CheckAccountAsync(profile, command, timeout); }
                    catch (Exception) { auth = null; }
                    status = AccountStatus.Probed(profile, binary, command.Redact(version), auth);
                }
            }
        }
        catch (Exception e)
        {
            string error = e is OperationCanceledException ? "The provider check timed out." : e.Message;
            status = AccountStatus.Failure(binary, command?.Redact(error) ?? error);
        }
        finally { stop.Dispose(); }
        if (statusChecks.GetValueOrDefault(profile.Id) != stop) return;
        statusChecks.Remove(profile.Id);
        if (!profiles.Current(profile) || stopping || host.Stopping.IsCancellationRequested) return;
        status["login"] = snapshots.Object(profile.Id)?["login"]?.DeepClone();
        snapshots[profile.Id] = status;
        Publish();
    }

    private async Task<JsonObject?> CheckAccountAsync(HarnessProfile profile, HarnessCommand command, CancellationToken cancel)
    {
        async Task<string> CaptureAsync(bool fallback, params IEnumerable<string> args)
        {
            var result = await command.Append(args).RunAsync(cancel, 15);
            if (result.Code != 0) return "";
            return (fallback && string.IsNullOrWhiteSpace(result.Output) ? result.Error : result.Output).Trim();
        }
        bool Has(string key) => !string.IsNullOrWhiteSpace(command.Variable(key));
        switch (profile.Kind)
        {
            case "claude_code":
            {
                var row = await command.Append("auth", "status", "--json").RunAsync(cancel, 15);
                return AccountStatus.Claude(ParseObject(row.Output), await AccountStatus.ClaudePlanAsync(command, cancel));
            }
            case "codex":
            {
                await using var pipe = await CodexApi.ConnectAsync(command, cancel);
                return AccountStatus.Codex(await pipe.RequestAsync("account/read", new JsonObject { ["refreshToken"] = false }, cancel));
            }
            case "pi":
                return AccountStatus.Pi(await AccountStatus.ReadAsync(Path.Combine(profile.ConfigDirectory(command), "auth.json"), cancel));
            case "open_code":
                return AccountStatus.OpenCode(await CaptureAsync(false, "auth", "list", "--standalone", "--format", "json"));
            case "cursor":
                return AccountStatus.Cursor(ParseObject(await CaptureAsync(true, "status", "--format", "json")),
                    Has("CURSOR_API_KEY") || Has("CURSOR_AUTH_TOKEN"));
            case "grok": return AccountStatus.Grok(await CaptureAsync(true, "models"));
            case "antigravity":
            {
                if (Has("GEMINI_API_KEY")) return AccountStatus.Summary(true, "Gemini API Key");
                if (Has("AGY_ADC_AUTH") && command.Variable("AGY_ADC_AUTH")?.Trim().ToLowerInvariant() is not ("false" or "0"))
                    return AccountStatus.Summary(true, "Google Cloud ADC");
                await using var probe = new AntigravitySession(ProbeBinding(profile, command, cancel));
                return AccountStatus.Summary(await probe.SignedInAsync(cancel));
            }
            default: return null;
        }
    }

    private JsonObject PrivateSnapshots()
    {
        var result = snapshots.Copy();
        if (!OperatingSystem.IsMacOS()) return result;
        var accounts = profiles.All().Where(p => p.Kind == "claude_code" && p.AccountAvailable).ToArray();
        if (accounts.Length < 2) return result;
        foreach (var item in accounts)
        {
            if (result.Object(item.Id) is not { } row || HarnessVersion.Parse(row.Text("version")) is not { } version ||
                version >= new Version(2, 1, 144)) continue;
            if (row.Text("status") != "Error") row["status"] = "Warning";
            row["diagnostic"] ??= "SharedCredentials";
        }
        return result;
    }

    private bool Checking => snapshots.Any(pair => pair.Value.Flag("checking")) ||
        versions.Any(pair => pair.Value.Flag("checking")) || host.Extras.Object("tcode_update").Flag("checking");
}
