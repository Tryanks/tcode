using System.Text.Json.Nodes;
using Tcode.Remote;
using static Tcode.Host.WorkspaceAccess;

namespace Tcode.Host;

internal sealed record MoveCheckout(string Label, string Path, JsonObject Kind, IReadOnlyList<string> Ignored);

internal sealed record MoveInspection(bool Git, int Branches, long Bytes, int Dirty, List<MoveCheckout> Checkouts, JsonArray Blockers)
{
    internal IEnumerable<string> Ignored => Checkouts.SelectMany(c => c.Ignored).Distinct(StringComparer.Ordinal);
}

internal static class MoveGit
{
    private static readonly string[] InProgress = ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply"];

    private static Dictionary<string, string?> EnvironmentForMove() => new()
    {
        ["GIT_AUTHOR_NAME"] = "Tcode", ["GIT_AUTHOR_EMAIL"] = "tcode@localhost",
        ["GIT_COMMITTER_NAME"] = "Tcode", ["GIT_COMMITTER_EMAIL"] = "tcode@localhost",
        ["GIT_AUTHOR_DATE"] = "@0 +0000", ["GIT_COMMITTER_DATE"] = "@0 +0000",
        ["GIT_CONFIG_GLOBAL"] = OperatingSystem.IsWindows() ? "NUL" : "/dev/null",
        ["GIT_CONFIG_NOSYSTEM"] = "1", ["GIT_ALLOW_PROTOCOL"] = "file", ["GIT_NO_LAZY_FETCH"] = "1",
        ["GIT_CONFIG_COUNT"] = "3", ["GIT_CONFIG_KEY_0"] = "core.hooksPath",
        ["GIT_CONFIG_VALUE_0"] = OperatingSystem.IsWindows() ? "NUL" : "/dev/null",
        ["GIT_CONFIG_KEY_1"] = "core.fsmonitor", ["GIT_CONFIG_VALUE_1"] = "false",
        ["GIT_CONFIG_KEY_2"] = "fetch.recurseSubmodules", ["GIT_CONFIG_VALUE_2"] = "false"
    };

    private static async Task<string> GitPathAsync(GitProcess git, string path)
        => Path.GetFullPath(await git.ReadAsync("rev-parse", "--git-path", path), git.Directory);

    private static async Task<string> CommonAsync(GitProcess git)
        => RealPath(Path.GetFullPath(await git.ReadAsync("rev-parse", "--git-common-dir"), git.Directory));

    private static IEnumerable<(string Path, bool IsCheckout)> Paths(JsonObject meta)
    {
        yield return (meta.Required("cwd"), meta["worktree"] != null);
        if (meta["worktree"] is JsonObject primary) yield return (primary.Required("root_project_path"), false);
        if (meta["other_worktrees"] is JsonArray others)
            foreach (var other in others.OfType<JsonObject>())
            {
                yield return (other.Required("path"), true);
                yield return (other.Required("root_project_path"), false);
            }
    }

    internal static async Task<MoveInspection> InspectAsync(string root, IReadOnlyList<JsonObject> threads, CancellationToken cancel)
    {
        var blockers = new JsonArray();
        var git = new GitProcess(root, cancel);
        var top = await git.RootAsync();
        bool repository = top != null && PathComparer.Equals(RealPath(top), RealPath(root));
        if (top != null && !repository) blockers.Add(Wire.Tag("inside_repository"));
        var folders = new List<(string Path, JsonObject Kind)> { (root, Wire.Tag("root")) };
        if (repository)
        {
            var common = await CommonAsync(git);
            var seen = new HashSet<string>(PathComparer) { root };
            foreach (var meta in threads)
                foreach (var (path, owned) in Paths(meta))
                {
                    if (!owned || !seen.Add(path) || !Directory.Exists(path)) continue;
                    var checkout = new GitProcess(path, cancel);
                    if (await checkout.RootAsync() is not string actual || !PathComparer.Equals(RealPath(actual), RealPath(path))
                        || !PathComparer.Equals(await CommonAsync(checkout), common)) continue;
                    folders.Add((path, new JsonObject
                    {
                        ["type"] = "worktree", ["thread_id"] = meta.Required("id"),
                        ["name"] = Path.GetFileName(Path.TrimEndingDirectorySeparator(path))
                    }));
                }
        }
        foreach (var meta in threads)
        {
            var missing = new HashSet<string>(PathComparer);
            foreach (var (path, owned) in Paths(meta))
                if ((!folders.Any(f => Within(f.Path, path)) ||
                     owned && !folders.Any(f => PathComparer.Equals(path, f.Path))) && missing.Add(path))
                    blockers.Add(Wire.Tag("missing_checkout", new JsonObject
                    {
                        ["thread"] = (string?)meta["title"] ?? meta.Required("id"), ["path"] = path
                    }));
        }
        if (!repository)
            return new(false, 0, top == null ? MoveTar.Size(root, cancel) : 0, 0, [], blockers);
        var branches = await git.BranchesAsync();
        long bytes = 0;
        foreach (var line in (await git.ReadAsync("count-objects", "-v")).Split('\n'))
        {
            var fields = line.Split(": ", 2);
            if (fields.Length == 2 && fields[0] is "size" or "size-pack" && long.TryParse(fields[1], out var kb))
                bytes = checked(bytes + kb * 1024);
        }
        var checkouts = new List<MoveCheckout>();
        int dirty = 0;
        foreach (var (path, kind) in folders)
        {
            var checkout = new GitProcess(path, cancel);
            bool interrupted = (await checkout.ReadAsync("ls-files", "--unmerged")).Length != 0;
            foreach (var state in InProgress)
                if (Path.Exists(await GitPathAsync(checkout, state))) { interrupted = true; break; }
            if (interrupted) blockers.Add(Wire.Tag("merge_in_progress", new JsonObject { ["path"] = path }));
            if ((await checkout.ReadAsync("status", "--porcelain")).Length != 0) dirty++;
            var seeds = await WorktreeSeeds.ReadAsync(checkout);
            checkouts.Add(new(checkouts.Count == 0 ? "root" : $"worktree-{checkouts.Count}", path, kind, seeds?.Paths ?? []));
        }
        return new(true, branches.Length, bytes, dirty, checkouts, blockers);
    }

    internal static async Task<JsonObject> BundleAsync(string id, string scratch, string output,
        IReadOnlyList<MoveCheckout> checkouts, CancellationToken cancel)
    {
        var source = new GitProcess(checkouts[0].Path, cancel);
        var objects = RealPath(await GitPathAsync(source, "objects"));
        if (objects.Contains(Path.PathSeparator)) throw new InvalidDataException("The Git object directory cannot be used as an alternate.");
        var format = await source.ReadAsync("rev-parse", "--show-object-format");
        var bare = Directory.CreateDirectory(Path.Combine(scratch, "repository.git")).FullName;
        var environment = EnvironmentForMove();
        var staging = new GitProcess(bare, cancel, environment);
        await staging.ReadAsync("init", "--bare", "--quiet", "--object-format=" + format);
        environment["GIT_ALTERNATE_OBJECT_DIRECTORIES"] = objects;
        var refs = await source.ReadAsync("for-each-ref", "--format=%(refname) %(objectname)");
        var updates = new System.Text.StringBuilder();
        foreach (var line in refs.Split('\n', StringSplitOptions.RemoveEmptyEntries))
            if (!line.StartsWith("refs/tcode/move/", StringComparison.Ordinal))
                updates.Append("create ").Append(line).Append('\n');
        if (updates.Length != 0)
            (await staging.RunAsync(["update-ref", "--stdin"], input: System.Text.Encoding.UTF8.GetBytes(updates.ToString())))
                .RequireSuccess("import repository refs");
        var snapshots = new JsonArray();
        foreach (var checkout in checkouts)
        {
            var prefix = $"refs/tcode/move/{id}/{checkout.Label}";
            var state = await SnapshotAsync(staging, checkout.Path, prefix, scratch, environment, cancel);
            snapshots.Add(new JsonObject
            {
                ["label"] = checkout.Label, ["kind"] = checkout.Kind.DeepClone(), ["source_path"] = checkout.Path, ["snapshot"] = state
            });
        }
        await staging.ReadAsync("bundle", "create", "--quiet", output, "--all");
        return new JsonObject { ["config"] = await ConfigAsync(source), ["checkouts"] = snapshots };
    }

    private static async Task<JsonObject> SnapshotAsync(GitProcess staging, string path, string prefix, string scratch,
        Dictionary<string, string?> environment, CancellationToken cancel)
    {
        var source = new GitProcess(path, cancel, environment);
        var headCommit = await source.OptionalAsync("rev-parse", "--quiet", "--verify", "HEAD^{commit}");
        var branch = await source.OptionalAsync("symbolic-ref", "--quiet", "HEAD");
        JsonObject head;
        if (branch?.StartsWith("refs/heads/", StringComparison.Ordinal) == true)
            head = Wire.Tag(headCommit == null ? "unborn" : "branch", branch["refs/heads/".Length..]);
        else if (headCommit != null)
        {
            var reference = prefix + "/head";
            await staging.ReadAsync("update-ref", reference, headCommit);
            head = Wire.Tag("detached", new JsonObject { ["head_ref"] = reference });
        }
        else throw new InvalidDataException("The checkout has no HEAD.");
        var index = await GitPathAsync(source, "index");
        async Task<string> CommitAsync(string name)
        {
            var temporary = Path.Combine(scratch, Guid.NewGuid().ToString("N"));
            if (File.Exists(index)) File.Copy(index, temporary);
            var copy = new GitProcess(path, cancel, new Dictionary<string, string?>(environment)
            {
                ["GIT_INDEX_FILE"] = temporary, ["GIT_OBJECT_DIRECTORY"] = Path.Combine(staging.Directory, "objects")
            });
            if (name == "worktree") await copy.ReadAsync("add", "-A");
            var tree = await copy.ReadAsync("write-tree");
            var arguments = new List<string> { "commit-tree", "--no-gpg-sign", tree, "-m", "Tcode move: " + name };
            if (headCommit != null) arguments.AddRange(["-p", headCommit]);
            var commit = await staging.ReadAsync(arguments.ToArray());
            await staging.ReadAsync("update-ref", prefix + "/" + name, commit);
            File.Delete(temporary);
            return prefix + "/" + name;
        }
        return new JsonObject
        {
            ["head"] = head, ["index_ref"] = await CommitAsync("index"), ["worktree_ref"] = await CommitAsync("worktree")
        };
    }

    private static void ValidateConfig(string key, string value)
    {
        var field = key[(key.LastIndexOf('.') + 1)..];
        if (key.Any(char.IsControl) || value.Any(char.IsControl)
            || !(key.StartsWith("remote.", StringComparison.Ordinal) && field is "url" or "pushurl" or "fetch" ||
                 key.StartsWith("branch.", StringComparison.Ordinal) && field is "remote" or "merge"))
            throw new InvalidDataException("Unexpected Git setting in the transfer.");
        if (field is "url" or "pushurl" && (value.StartsWith('-') || value.Contains("::", StringComparison.Ordinal)
            || Uri.TryCreate(value, UriKind.Absolute, out var uri) &&
                (uri.UserInfo.Contains(':') || uri.Scheme is "http" or "https" && !string.IsNullOrEmpty(uri.UserInfo))))
            throw new InvalidDataException("Remove embedded credentials or remote helper syntax before moving this repository.");
    }

    private static async Task<JsonArray> ConfigAsync(GitProcess source)
    {
        var result = await source.TryAsync("config", "--local", "--null", "--get-regexp",
            @"^(remote\..*\.(url|pushurl|fetch)|branch\..*\.(remote|merge))$");
        var settings = new JsonArray();
        if (result.ExitCode == 1) return settings;
        result.RequireSuccess("read repository settings");
        if (result.Truncated) throw new InvalidDataException("The Git configuration is too large.");
        foreach (var item in result.Text.Split('\0', StringSplitOptions.RemoveEmptyEntries))
        {
            var pair = item.Split('\n', 2);
            if (pair.Length != 2) throw new InvalidDataException("Malformed repository setting.");
            ValidateConfig(pair[0], pair[1]);
            settings.Add(new JsonArray(pair[0], pair[1]));
        }
        return settings;
    }

    private static string CheckRef(JsonObject snapshot, string name, string prefix)
    {
        var key = name + "_ref";
        if (snapshot.Required(key) != prefix + "/" + name) throw new InvalidDataException("Unexpected checkout snapshot reference.");
        return snapshot.Required(key);
    }

    private static async Task RestoreFilesAsync(GitProcess git, JsonObject snapshot, string prefix)
    {
        await git.ReadAsync("-c", "filter.lfs.smudge=", "-c", "filter.lfs.process=", "-c", "filter.lfs.required=false",
            "read-tree", "--reset", "-u", CheckRef(snapshot, "worktree", prefix));
        await git.ReadAsync("read-tree", CheckRef(snapshot, "index", prefix));
    }

    internal static async Task<Dictionary<string, string>> RestoreAsync(string id, string data, string root, string bundle,
        JsonObject manifest, List<string> made, CancellationToken cancel)
    {
        var environment = EnvironmentForMove();
        var git = new GitProcess(root, cancel, environment);
        var worktrees = Path.Combine(data, "worktrees");
        var locations = new Dictionary<string, string>(StringComparer.Ordinal);
        var checkouts = manifest["checkouts"] as JsonArray ?? throw new InvalidDataException("Missing checkouts.");
        if (checkouts.Count == 0) throw new InvalidDataException("No root checkout.");
        await using (var file = File.OpenRead(bundle))
        using (var reader = new StreamReader(file))
        {
            var version = await reader.ReadLineAsync(cancel);
            var algorithm = "sha1";
            if (version == "# v3 git bundle")
            {
                while (await reader.ReadLineAsync(cancel) is string line && line.StartsWith('@'))
                    if (line == "@object-format=sha256") algorithm = "sha256";
            }
            await git.ReadAsync("init", "--quiet", "--object-format=" + algorithm);
        }
        await git.ReadAsync("-c", "fetch.fsckObjects=true", "-c", "transfer.fsckObjects=true",
            "fetch", "--quiet", "--no-recurse-submodules", "--no-write-fetch-head", "--update-head-ok", bundle, "refs/*:refs/*");
        for (var i = 0; i < checkouts.Count; i++)
        {
            var item = checkouts[i]!.AsObject();
            var label = item.Required("label");
            if (label != (i == 0 ? "root" : "worktree-" + i))
                throw new InvalidDataException("Invalid checkout order.");
            var prefix = $"refs/tcode/move/{id}/{label}";
            var state = item["snapshot"]!.AsObject();
            var head = state["head"]!.AsObject();
            var detached = head.Required("type") == "detached";
            var target = detached ? CheckRef(head["content"]!.AsObject(), "head", prefix) : head.Required("content");
            if (!detached)
            {
                if (head.String("type") is not ("branch" or "unborn") || target.StartsWith('-'))
                    throw new InvalidDataException("Invalid branch name.");
                await git.ReadAsync("check-ref-format", "refs/heads/" + target);
                if (head.String("type") == "branch") await git.ResolveAsync("refs/heads/" + target);
            }
            if (i == 0)
            {
                if ((string?)item["kind"]?["type"] != "root") throw new InvalidDataException("Invalid root checkout.");
                if (detached) await git.ReadAsync("update-ref", "--no-deref", "HEAD", await git.ResolveAsync(target));
                else await git.ReadAsync("symbolic-ref", "HEAD", "refs/heads/" + target);
                await RestoreFilesAsync(git, state, prefix);
                locations.Add(label, root);
            }
            else
            {
                if (item["kind"] is not JsonObject kind || (string?)kind["type"] != "worktree" || head.String("type") == "unborn")
                    throw new InvalidDataException("Missing named checkout.");
                Directory.CreateDirectory(worktrees);
                var path = await GitWorktrees.LocationAsync(git, RealPath(worktrees), kind.Required("name"));
                if (Path.Exists(path)) throw new IOException($"The worktree {path} is already present.");
                MovePlacement.ClaimFolder(path, made);
                if (detached) await git.ReadAsync("worktree", "add", "--quiet", "--no-checkout", "--detach", path, target);
                else await git.ReadAsync("worktree", "add", "--quiet", "--no-checkout", path, target);
                await RestoreFilesAsync(new GitProcess(path, cancel, environment), state, prefix);
                locations.Add(label, path);
            }
        }
        var refs = await git.ReadAsync("for-each-ref", "--format=%(refname)", "refs/tcode/move/");
        foreach (var reference in refs.Split('\n', StringSplitOptions.RemoveEmptyEntries)) await git.ReadAsync("update-ref", "-d", reference);
        foreach (var setting in manifest["config"]!.AsArray())
        {
            var key = setting![0]!.GetValue<string>();
            var value = setting[1]!.GetValue<string>();
            ValidateConfig(key, value);
            await git.ReadAsync("config", "--local", "--add", key, value);
        }
        return locations;
    }
}
