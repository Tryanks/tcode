using System.Text.Json.Nodes;
using Tcode.Host.Providers;

namespace Tcode.Host;

public sealed partial class ProviderModule
{
    private sealed class LoginJob(HarnessProfile profile, CancellationToken stopping)
    {
        internal HarnessProfile Profile => profile;
        internal CancellationTokenSource Stop { get; } = CancellationTokenSource.CreateLinkedTokenSource(stopping);
        internal HarnessProcess? Process { get; set; }
        internal HashSet<string> Submitted { get; } = [];
        internal string Redact(string message)
        {
            foreach (var code in Submitted) message = message.Replace(code, "[redacted]", StringComparison.Ordinal);
            return message;
        }
    }

    private readonly Dictionary<string, LoginJob> logins = [];

    private void RegisterLogin()
    {
        profiles.Login += StartLogin;
        host.Command("start_provider_login", call =>
        {
            StartLogin(call.Args.Required("profile_id"));
            return Wire.Unit();
        });
        host.Command("submit_provider_login_code", SubmitCodeAsync);
        host.Command("cancel_provider_login", call =>
        {
            CancelLogin(call.Args.Required("profile_id"));
            return Wire.Unit();
        });
        host.Command("logout_provider", call =>
        {
            string id = call.Args.Required("profile_id");
            var profile = LoginProfile(id);
            CancelLogin(id);
            var job = new LoginJob(profile, host.Stopping);
            logins.Add(id, job);
            Run(LogoutAsync(job));
            return Wire.Unit();
        });
    }

    private HarnessProfile LoginProfile(string id)
    {
        var profile = profiles.Resolve(id);
        if (!profile.AccountAvailable || !ProviderCapabilities.For(profile.Kind).Flag("account_login"))
            throw new ProtocolException("no_account_login", "This configuration uses a provider key or an external sign-in.");
        return profile;
    }

    private void SetLogin(string id, JsonObject? value)
    {
        var snapshot = snapshots.Object(id);
        if (snapshot is null) snapshots[id] = snapshot = AccountStatus.Empty();
        snapshot["login"] = value;
        Publish();
    }

    private void CancelLogin(string id)
    {
        if (logins.Remove(id, out var login)) login.Stop.Cancel();
        if (snapshots.Object(id)?["login"] is not null) SetLogin(id, null);
    }

    private void StartLogin(string id)
    {
        if (logins.ContainsKey(id)) return;
        var job = new LoginJob(LoginProfile(id), host.Stopping);
        logins.Add(id, job);
        SetLogin(id, Wire.Tag("starting"));
        Run(LoginAsync(job));
    }

    private async Task<JsonObject> SubmitCodeAsync(HostCall call)
    {
        var id = call.Args.Required("profile_id");
        var code = call.Args.Required("code").Trim();
        if (code.IndexOfAny(['\n', '\r', '\0']) >= 0)
            throw new ProtocolException("invalid_login_code", "The sign-in code must be a single line.");
        if (!logins.TryGetValue(id, out var job) || job.Process is not { } process ||
            snapshots.Object(id).Object("login").Text("type") != "awaiting_code")
            throw new ProtocolException("login_expired", "The account is no longer waiting for a code.");
        job.Submitted.Add(code);
        SetLogin(id, Wire.Tag("finishing"));
        try { await process.WriteAsync(code, job.Stop.Token); }
        catch (Exception e) when (e is IOException or ObjectDisposedException or InvalidOperationException)
        {
            CancelLogin(id);
            throw new ProtocolException("login_expired", "The sign-in process has closed.");
        }
        return Wire.Unit();
    }

    private bool CurrentLogin(LoginJob job)
        => logins.GetValueOrDefault(job.Profile.Id) == job && !job.Stop.IsCancellationRequested && profiles.Current(job.Profile);

    private async Task LoginAsync(LoginJob job)
    {
        var profile = job.Profile;
        var token = job.Stop.Token;
        HarnessCommand? command = null;
        try
        {
            using var scratch = new ProbeFolder();
            command = await profiles.CommandAsync(profile, scratch.Path);
            command = profile.Kind switch
            {
                "claude_code" => command.Append("auth", "login"),
                "codex" => command.Append("login", "--device-auth"),
                "antigravity" => command.Append("acp", "--login"),
                _ => throw new InvalidOperationException("Account sign-in is unavailable.")
            };
            await using var process = await HarnessProcess.StartAsync(command, token, false);
            job.Process = process;
            var output = new LoginOutput(profile.Kind);
            var errors = new LoginOutput(profile.Kind);
            string diagnostic = "";
            using var drain = CancellationTokenSource.CreateLinkedTokenSource(token);
            var reading = Task.WhenAll(ReadAsync(process.Output, output), ReadAsync(process.Errors, errors));
            var result = await process.ExitCodeAsync(token);
            drain.CancelAfter(TimeSpan.FromSeconds(1));
            try { await reading; }
            catch (OperationCanceledException) when (!token.IsCancellationRequested) { }
            if (!CurrentLogin(job)) return;
            if (result != 0) throw new InvalidOperationException(output.Failure(diagnostic, result));
            AccountChanged(profile);

            async Task ReadAsync(StreamReader input, LoginOutput parser)
            {
                char[] buffer = new char[4096];
                while (await input.ReadAsync(buffer, drain.Token) is var size && size > 0)
                {
                    if (!CurrentLogin(job)) return;
                    var text = new string(buffer, 0, size);
                    if (parser == errors)
                    {
                        diagnostic += text;
                        if (diagnostic.Length > 16384) diagnostic = diagnostic[^16384..];
                    }
                    if (parser.Feed(text) is { } update) SetLogin(profile.Id, update);
                }
            }
        }
        catch (Exception error)
        {
            if (CurrentLogin(job))
            {
                var message = job.Redact(command?.Redact(error.Message) ?? error.Message);
                SetLogin(profile.Id, Wire.Tag("failed", new JsonObject { ["message"] = message }));
            }
        }
        finally
        {
            if (logins.GetValueOrDefault(profile.Id) == job) logins.Remove(profile.Id);
            job.Stop.Dispose();
            job.Submitted.Clear();
        }
    }

    private async Task LogoutAsync(LoginJob job)
    {
        var profile = job.Profile;
        var token = job.Stop.Token;
        HarnessCommand? command = null;
        try
        {
            using var scratch = new ProbeFolder();
            command = await profiles.CommandAsync(profile, scratch.Path);
            if (profile.Kind == "antigravity")
            {
                using var deadline = CancellationTokenSource.CreateLinkedTokenSource(token);
                deadline.CancelAfter(TimeSpan.FromSeconds(30));
                await using var probe = new AntigravitySession(ProbeBinding(profile, command, deadline.Token));
                await probe.LogoutAsync(deadline.Token);
            }
            else
            {
                var logout = profile.Kind == "claude_code" ? command.Append("auth", "logout") : command.Append("logout");
                (await logout.RunAsync(token)).RequireSuccess();
            }
            if (CurrentLogin(job)) AccountChanged(profile);
        }
        catch (Exception error)
        {
            if (CurrentLogin(job)) host.Notify("error", Wire.Tag("provider_message", command?.Redact(error.Message) ?? error.Message));
        }
        finally
        {
            if (logins.GetValueOrDefault(profile.Id) == job) logins.Remove(profile.Id);
            job.Stop.Dispose();
        }
    }

    private void AccountChanged(HarnessProfile profile)
    {
        logins.Remove(profile.Id);
        snapshots.Remove(profile.Id);
        CancelUsage(profile.Id);
        if (statusChecks.Remove(profile.Id, out var old)) old.Cancel();
        if (profile.Builtin) BeginListing(profile);
        CheckProfile(profile);
        BeginUsage(profile, true);
        Publish();
    }
}
