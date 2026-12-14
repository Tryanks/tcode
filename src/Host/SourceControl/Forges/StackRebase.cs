using System.Text.Json.Nodes;

namespace Tcode.Host.Forges;

internal sealed record RebaseLayer(long Number, string Branch, string Head);
internal sealed record RebaseIdentity(string Name, string Email);

internal sealed class StackRebase(string remote, string baseBranch, RebaseLayer[] layers, RebaseIdentity identity,
    string? authorization = null)
{
    internal static async Task<RebaseIdentity?> IdentityAsync(CancellationToken cancel)
    {
        var git = new GitProcess(Path.GetTempPath(), cancel);
        var name = await git.OptionalAsync("config", "--global", "--get", "user.name");
        var email = await git.OptionalAsync("config", "--global", "--get", "user.email");
        return string.IsNullOrWhiteSpace(name) || string.IsNullOrWhiteSpace(email) ? null : new(name, email);
    }

    internal JsonArray Progress() => ForgeJson.Items(layers.Select(layer => new JsonObject
    {
        ["number"] = layer.Number, ["branch"] = layer.Branch, ["step"] = Wire.Tag("waiting")
    }));

    internal async Task<JsonObject> RunAsync(Action<int, JsonObject> progress, CancellationToken stop)
    {
        DirectoryInfo? scratch = null;
        string step = "preparing";
        int index = 0;
        var pushed = new JsonArray();
        var current = new JsonArray();

        JsonObject Fail(JsonObject reason)
        {
            progress(index, Wire.Tag("failed", new JsonObject { ["reason"] = reason.DeepClone() }));
            var remaining = new JsonArray();
            for (int i = index + 1; i < layers.Length; ++i)
            {
                progress(i, Wire.Tag("not_started"));
                remaining.Add(layers[i].Number);
            }
            return Wire.Tag("rebase_stopped", new JsonObject
            {
                ["pushed"] = pushed, ["failed"] = layers[index].Number, ["reason"] = reason, ["untouched"] = remaining
            });
        }
        try
        {
            if (layers.Length == 0) return Wire.Tag("up_to_date");
            scratch = Directory.CreateTempSubdirectory("tcode-stack-");
            var env = new Dictionary<string, string?>
            {
                ["GIT_CONFIG_COUNT"] = "3", ["GIT_CONFIG_KEY_0"] = "user.name", ["GIT_CONFIG_VALUE_0"] = identity.Name,
                ["GIT_CONFIG_KEY_1"] = "user.email", ["GIT_CONFIG_VALUE_1"] = identity.Email,
                ["GIT_CONFIG_KEY_2"] = "commit.gpgSign", ["GIT_CONFIG_VALUE_2"] = "false"
            };
            var transfer = new Dictionary<string, string?>(env);
            if (authorization != null)
            {
                transfer["GIT_CONFIG_COUNT"] = "6";
                transfer["GIT_CONFIG_KEY_3"] = $"http.{remote}.extraHeader";
                transfer["GIT_CONFIG_VALUE_3"] = $"Authorization: {authorization}";
                transfer["GIT_CONFIG_KEY_4"] = "http.followRedirects";
                transfer["GIT_CONFIG_VALUE_4"] = "false";
                transfer["GIT_CONFIG_KEY_5"] = "credential.helper";
                transfer["GIT_CONFIG_VALUE_5"] = "";
                transfer["GIT_TRACE_CURL"] = null;
                transfer["GIT_CURL_VERBOSE"] = null;
            }
            var git = new GitProcess(scratch.FullName, stop, env);
            var network = new GitProcess(scratch.FullName, stop, transfer);
            await git.ReadAsync("init", "--quiet");
            await git.ReadAsync("remote", "add", "origin", remote);
            var branches = layers.Select(layer => layer.Branch).Prepend(baseBranch).ToArray();
            foreach (var branch in branches)
                if (branch.StartsWith('-') || await git.ReadAsync("check-ref-format", "--branch", branch) != branch)
                    return Fail(Wire.Tag("lease_refused"));
            string Ref(string branch) => $"refs/remotes/origin/{branch}";
            step = "fetching";
            await network.ReadAsync(["fetch", "--quiet", "--no-tags", "origin",
                .. branches.Select(branch => $"+refs/heads/{branch}:{Ref(branch)}")]);
            string oldParent = Ref(baseBranch);
            string newParent = oldParent;
            for (; index < layers.Length; ++index)
            {
                var layer = layers[index];
                step = "fork_point";
                progress(index, Wire.Tag("rebasing"));
                var fetched = await git.ResolveAsync(Ref(layer.Branch));
                if (fetched != layer.Head) return Fail(Wire.Tag("lease_refused"));
                var fork = index == 0 ? await git.ReadAsync("merge-base", oldParent, fetched) : oldParent;
                step = "checking_out";
                await git.ReadAsync("checkout", "--quiet", "--detach", fetched);
                step = "rebasing";
                var result = await git.TryAsync("rebase", "--quiet", "--onto", newParent, fork);
                if (result.ExitCode != 0)
                {
                    bool conflicted = (await git.ReadAsync("ls-files", "-u")).Length > 0;
                    await git.TryAsync("rebase", "--abort");
                    if (conflicted) return Fail(Wire.Tag("conflict"));
                    result.RequireSuccess("git rebase");
                }
                var rebased = await git.ResolveAsync("HEAD");
                if (rebased == fetched)
                {
                    current.Add(layer.Number);
                    progress(index, Wire.Tag("already_current"));
                }
                else
                {
                    step = "pushing";
                    progress(index, Wire.Tag("pushing"));
                    var push = await network.TryAsync("push", "--quiet", $"--force-with-lease=refs/heads/{layer.Branch}:{fetched}",
                        "origin", $"{rebased}:refs/heads/{layer.Branch}");
                    if (push.ExitCode != 0 && push.Error.Contains("stale info", StringComparison.Ordinal)) return Fail(Wire.Tag("lease_refused"));
                    push.RequireSuccess("git push");
                    pushed.Add(layer.Number);
                    progress(index, Wire.Tag("pushed", new JsonObject { ["from"] = fetched, ["to"] = rebased }));
                }
                newParent = rebased;
                oldParent = fetched;
            }
            return Wire.Tag("rebased", new JsonObject { ["pushed"] = pushed, ["current"] = current });
        }
        catch (OperationCanceledException) when (stop.IsCancellationRequested)
        {
            return Fail(Wire.Tag(step == "pushing" ? "push_unconfirmed" : "stopped"));
        }
        catch (Exception ex) when (ex is IOException or ProtocolException or UnauthorizedAccessException)
        {
            var detail = ex.Message.Trim().Split('\n')[^1];
            if (authorization != null && step is "fetching" or "pushing") detail = $"Git failed while {step}.";
            return Fail(Wire.Tag("git", new JsonObject { ["step"] = step, ["message"] = detail }));
        }
        finally
        {
            if (scratch != null)
            {
                try
                {
                    if (OperatingSystem.IsWindows())
                        foreach (var file in scratch.EnumerateFiles("*", SearchOption.AllDirectories))
                            file.Attributes &= ~FileAttributes.ReadOnly;
                    scratch.Delete(true);
                }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
                {
                    Console.Error.WriteLine($"Could not remove temporary stack directory: {ex.Message}");
                }
            }
        }
    }
}
