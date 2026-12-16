using System.Text.Json.Nodes;
using Tcode.Host.Providers;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host;

public sealed partial class ProviderModule
{
    private readonly Dictionary<string, CancellationTokenSource> readingUsage = [];

    private void RegisterUsage()
    {
        profiles.Published += () =>
        {
            if (readingUsage.Count == 0 && usage.Count == 0) return;
            foreach (var profile in profiles.All())
                if (!profile.Enabled && profile.Kind != "acp") CancelUsage(profile.Id);
        };
        host.Command("refresh_provider_usage", call =>
        {
            CheckUsage();
            return Wire.Unit();
        });
    }

    private void CheckUsage()
    {
        foreach (var account in profiles.All()) BeginUsage(account);
        Publish();
    }

    private void CancelUsage(string id)
    {
        if (readingUsage.Remove(id, out var active)) active.Cancel();
        usage.Remove(id);
    }

    private void BeginUsage(HarnessProfile profile, bool staleOnly = false, string? sessionId = null)
    {
        if (stopping || host.Stopping.IsCancellationRequested || !profile.Enabled || !profile.AccountAvailable ||
            readingUsage.ContainsKey(profile.Id) || !profiles.Current(profile) ||
            profile.Builtin && profile.Kind == "codex" && modelLoading.Flag(profile.Kind) ||
            snapshots.Object(profile.Id) is { } row && !row.Flag("installed") && !row.Flag("checking") ||
            staleOnly && NowSeconds - usage.Object(profile.Id).Number("fetched_at") < 120) return;
        var stop = CancellationTokenSource.CreateLinkedTokenSource(host.Stopping);
        readingUsage.Add(profile.Id, stop);
        var live = sessions.FirstOrDefault(item => item.Profile.Slot == profile.Slot && item.Profile.Revision == profile.Revision && !item.Closed && !item.ConfigurationChanged &&
            (sessionId is null || item.Launch.SessionId == sessionId));
        Run(ReadUsageAsync(profile, stop, live));
    }

    private async Task ReadUsageAsync(HarnessProfile profile, CancellationTokenSource stop, ProviderSession? live)
    {
        var cancel = stop.Token;
        HarnessCommand? command = null;
        JsonObject result;
        try
        {
            using var scratch = new ProbeFolder();
            command = await profiles.CommandAsync(profile, scratch.Path);
            JsonObject? payload = null;
            if (live is not null && profile.Kind is "codex" or "claude_code")
            {
                using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancel);
                timeout.CancelAfter(TimeSpan.FromSeconds(20));
                try { payload = await live.UsageAsync(timeout.Token); }
                catch (Exception error) when (!cancel.IsCancellationRequested &&
                    error is OperationCanceledException or IOException or ObjectDisposedException or TimeoutException) { }
            }
            if (payload is null)
            {
                using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancel);
                deadline.CancelAfter(TimeSpan.FromSeconds(45));
                payload = await ReadOfflineUsageAsync(profile, command, deadline.Token);
            }
            result = AccountUsage.Parse(profile.Kind, payload);
            if (result.Text("error") is { } message) result["error"] = command.Redact(message);
            if (profile.Kind == "claude_code" && await AccountStatus.ClaudePlanAsync(command, cancel) is { } plan)
                result["plan"] = plan;
        }
        catch (Exception error)
        {
            result = AccountUsage.Failed(error is OperationCanceledException ? "Timed out while reading usage." :
                command?.Redact(error.Message) ?? error.Message);
        }
        finally { stop.Dispose(); }
        if (readingUsage.GetValueOrDefault(profile.Id) != stop) return;
        readingUsage.Remove(profile.Id);
        SaveUsage(profile, result);
    }

    private void SaveUsage(HarnessProfile profile, JsonObject next)
    {
        if (host.Stopping.IsCancellationRequested || !profiles.Current(profile) || !profiles.Resolve(profile.Id).Enabled) return;
        usage[profile.Id] = AccountUsage.Combine(next, usage.Object(profile.Id));
        Publish();
    }

    private async Task<JsonObject> ReadOfflineUsageAsync(HarnessProfile profile, HarnessCommand command, CancellationToken cancel)
    {
        switch (profile.Kind)
        {
            case "claude_code":
            {
                await using var pipe = await JsonPipe.OpenAsync(ClaudeSession.Prepare(command), false, cancel);
                pipe.Message = message =>
                {
                    if (message.Text("type") == "control_response") ClaudeSession.Response(pipe, message);
                    return ValueTask.CompletedTask;
                };
                pipe.StartReading();
                return await ClaudeSession.RequestAsync(pipe, "get_usage", new(), cancel);
            }
            case "codex":
            {
                await using var pipe = await CodexApi.ConnectAsync(command, cancel);
                return await pipe.RequestAsync("account/rateLimits/read", new(), cancel);
            }
            case "antigravity":
            {
                if (!string.IsNullOrWhiteSpace(command.Variable("GEMINI_API_KEY")))
                    throw new InvalidOperationException("Antigravity reports usage only for Google sign-in.");
                await using (var probe = new AntigravitySession(ProbeBinding(profile, command, cancel)))
                    if (!await probe.SignedInAsync(cancel)) throw new InvalidOperationException("Sign in to Antigravity to see usage.");
                var answer = await command.Append("--print", "/usage", "--output-format", "json").RunAsync(cancel);
                if (ParseObject(answer.Output) is { } envelope) return envelope;
                answer.RequireSuccess();
                throw new InvalidDataException("Antigravity returned an invalid usage response.");
            }
            default: throw new NotSupportedException("Account usage is unavailable for this provider.");
        }
    }

    private async Task ListingUsageAsync(JsonPipe pipe, HarnessProfile profile, HarnessCommand command, CancellationToken cancel)
    {
        JsonObject data;
        try
        {
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancel);
            timeout.CancelAfter(TimeSpan.FromSeconds(10));
            data = AccountUsage.Parse("codex", await pipe.RequestAsync("account/rateLimits/read", new(), timeout.Token));
        }
        catch (Exception error) when (!cancel.IsCancellationRequested)
        {
            data = AccountUsage.Failed(command.Redact(error.Message));
        }
        cancel.ThrowIfCancellationRequested();
        SaveUsage(profile, data);
    }
}
