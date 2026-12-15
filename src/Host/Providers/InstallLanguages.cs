using System.Text.Json;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class InstallProbe
{
    private DirectoryInfo? PackageRoot(string executable)
    {
        if (package is null) return null;
        for (var dir = new FileInfo(executable).Directory; dir is not null; dir = dir.Parent)
        {
            var manifest = ParseObject(Read(Path.Combine(dir.FullName, "package.json")));
            if (manifest.Text("name") != package) continue;
            var path = manifest.Text("bin") ?? manifest.Object("bin").Text(harness.Program!);
            if (path is not null && Same(Path.Combine(dir.FullName, path), executable)) return dir;
        }
        return null;
    }

    internal static string? PackageVersion(string text, bool yarn)
    {
        if (yarn) return text.Split('\n').Select(line => ParseObject(line).Trimmed("data")).FirstOrDefault(value => value is not null);
        try
        {
            var data = JsonNode.Parse(text);
            if (data is JsonArray { Count: 1 } rows) data = rows[0];
            return data is JsonValue scalar && scalar.TryGetValue<string>(out var version) ? version : null;
        }
        catch (JsonException) { return null; }
    }

    private static Func<CancellationToken, Task<string?>> PackageQuery(HarnessCommand query, bool yarn = false)
        => async token => PackageVersion((await query.RunAsync(token, 30)).RequireSuccess(), yarn) ?? throw Unread(query.Program);

    private async Task<Installation?> JavaScriptAsync()
    {
        if (package is null) return null;
        var target = package + "@latest";
        bool shim = OperatingSystem.IsWindows() && Path.GetExtension(actual).Equals(".cmd", StringComparison.OrdinalIgnoreCase);
        var path = actual;
        if (shim)
        {
            var wrapper = At(binary).StartInfo();
            path = wrapper.ArgumentList.FirstOrDefault() ?? wrapper.FileName;
        }
        if (PackageRoot(path) is not { } folder) return null;
        foreach (var manager in new[] { "pnpm", "yarn", "npm" })
        {
            var global = await OutputAsync(manager, manager == "yarn" ? ["global", "dir"] : ["root", "--global"]);
            if (global is null) continue;
            string root = manager == "yarn" ? Path.Combine(global, "node_modules") : global;
            if (!Same(Path.Combine(root, package), folder.FullName)) continue;
            string[] location = manager switch
            {
                "npm" => ["prefix", "--global"], "yarn" => ["global", "bin"], _ => ["bin", "--global"]
            };
            var bin = await OutputAsync(manager, location);
            if (bin is null || !Path.IsPathFullyQualified(bin) || shim && !Same(Path.GetDirectoryName(actual), bin)) continue;
            var query = Find(manager, manager == "yarn" ? "info" : "view", target, "version", "--json");
            if (query is null) continue;
            HarnessCommand update;
            switch (manager)
            {
                case "npm":
                    if (!Same(root, Path.Combine(bin, OperatingSystem.IsWindows() ? "node_modules" : "lib/node_modules"))) continue;
                    update = At(query.Program, "install", "--global", "--prefix", bin, "--", target);
                    query = query.Append("--global", "--prefix", bin);
                    break;
                case "pnpm":
                    if (Directory.GetParent(root)?.Parent?.FullName is not { } globalDir) continue;
                    update = At(query.Program, "add", "--global", "--global-dir", globalDir, "--global-bin-dir", bin, "--", target);
                    break;
                default:
                    if (Directory.GetParent(bin)?.FullName is not { } prefix) continue;
                    update = At(query.Program, "global", "add", "--global-folder", global, "--prefix", prefix, "--", target);
                    break;
            }
            var prepare = manager == "npm" ? At(query.Program, "cache", "add", "--prefix", bin, "--", target) : null;
            return new(manager, update, PackageQuery(query, manager == "yarn"), Prepare: prepare);
        }
        if (await OutputAsync("bun", "pm", "bin", "--global") is not { } bun ||
            !Same(Path.Combine(bun, harness.Program!), actual)) return null;
        for (var dir = folder; dir?.Parent is not null; dir = dir.Parent)
        {
            if (dir.Name != "node_modules" || !Same(Path.Combine(dir.FullName, package), folder.FullName)) continue;
            var details = ParseObject(Read(Path.Combine(dir.Parent.FullName, "package.json")));
            if (details.Object("dependencies")?[package] is null) continue;
            var edit = Find("bun", "add", "--global", "--", target)!;
            edit = edit with { Environment = new Dictionary<string, string>(edit.Environment)
            {
                ["BUN_INSTALL_BIN"] = bun, ["BUN_INSTALL_GLOBAL_DIR"] = dir.Parent.FullName
            }};
            return new("bun", edit, PackageQuery(edit with { Arguments = ["info", target, "version", "--json"] }));
        }
        return null;
    }

    private async Task<Installation?> VersionManagerAsync()
    {
        if (home is null) return null;
        var volta = environment.Variable("VOLTA_HOME") ?? Path.Combine(home, ".volta");
        if (In(binary, volta) || In(actual, volta))
        {
            var path = Canonical(await OutputAsync("volta", "which", harness.Program!));
            if (path is null || !Same(Path.GetDirectoryName(binary), Path.Combine(volta, "bin")) && !Same(path, actual) ||
                PackageRoot(path) is null) return new("volta");
            var target = package + "@latest";
            var npm = Canonical(await OutputAsync("volta", "which", "npm"));
            return new("volta", Find("volta", "install", target),
                npm is null ? null : PackageQuery(At(npm, "view", target, "version", "--json")));
        }
        var asdf = environment.Variable("ASDF_DATA_DIR") ?? Path.Combine(home, ".asdf");
        return In(binary, Path.Combine(asdf, "shims")) || In(actual, Path.Combine(asdf, "installs")) ? new("asdf") : null;
    }

    private async Task<Installation?> MiseAsync()
    {
        var data = environment.Variable("MISE_DATA_DIR") ?? Path.Combine(environment.Variable("XDG_DATA_HOME") ??
            Path.Combine(home ?? "", ".local", "share"), "mise");
        bool shim = In(binary, environment.Variable("MISE_SHIMS_DIR") ?? Path.Combine(data, "shims"));
        var fallback = shim || In(actual, Path.Combine(data, "installs")) ? new Installation("mise") : null;
        var tools = ParseObject(await OutputAsync("mise", "ls", "--json"));
        if (tools is null || Canonical(await OutputAsync("mise", "which", harness.Program!)) is not { } selected ||
            !shim && !Same(selected, actual)) return fallback;
        foreach (var tool in tools.Select(pair => pair.Key))
        {
            var row = tools.Rows(tool).FirstOrDefault(item => In(selected, item.Text("install_path")));
            if (row is null || tool.StartsWith('-')) continue;
            var backend = ParseObject(await OutputAsync("mise", "tool", tool, "--json")).Text("backend");
            if (backend is "core:node" or "core:bun" or "core:deno" or "asdf:nodejs" or "vfox:nodejs" or
                "aqua:oven-sh/bun" or "github:oven-sh/bun" or "npm:pnpm" or "npm:yarn") return shim ? new("mise") : null;
            bool valid = backend?.Split(':', 2) switch
            {
                ["npm", var name] => name == package,
                ["aqua" or "github" or "ubi", var repository] => (harness.Kind, repository) is ("claude_code", "anthropics/claude-code")
                    or ("codex", "openai/codex") or ("pi", "earendil-works/pi") or ("open_code", "anomalyco/opencode"),
                _ => false
            };
            if (!valid || !row.Flag("active") || !row.Flag("installed") || row.Object("source").Text("path") is null ||
                row.Text("requested_version") is not { } requested || requested.StartsWith("path:", StringComparison.Ordinal) ||
                requested.StartsWith("ref:", StringComparison.Ordinal) || row.Text("version") is not { } current) return new("mise");
            var query = Find("mise", "outdated", "--json", "--", tool)!;
            return new("mise", At(query.Program, "upgrade", "--yes", "--", tool), async token =>
            {
                var result = ParseObject((await query.RunAsync(token)).RequireSuccess()) ?? throw Unread("mise");
                if (result.Count == 0) return current;
                return result.Object(tool).Text("latest");
            });
        }
        return fallback;
    }

    internal static string? BrewVersion(JsonObject? info, string target, bool cask)
    {
        var row = info.Rows(cask ? "casks" : "formulae").FirstOrDefault(entry => BrewName(entry, cask) == target);
        return row.Flag("pinned") ? null : cask ? row.Text("version") : row.Object("versions").Text("stable");
    }

    private static string? BrewName(JsonObject row, bool cask)
        => row.Text(cask ? "full_token" : "full_name") ?? row.Text(cask ? "token" : "name");

    private async Task<Installation?> BrewAsync()
    {
        if (ParseObject(await OutputAsync("brew", "info", "--json=v2", "--installed")) is not { } info ||
            await OutputAsync("brew", "--prefix") is not { } prefix) return null;
        foreach (bool cask in new[] { false, true })
            foreach (var row in info.Rows(cask ? "casks" : "formulae"))
            {
                var target = BrewName(row, cask);
                var name = row.Text(cask ? "token" : "name");
                if (name is null || target is null || target.StartsWith('-') || (harness.Kind, name) is not
                    (("claude_code", "claude-code" or "claude-code@latest") or ("codex", "codex" or "codex@alpha") or
                    ("pi", "pi-coding-agent") or ("open_code", "opencode" or "opencode-v2"))) continue;
                var owned = cask ? In(actual, Path.Combine(prefix, "Caskroom", name)) && row["installed"] is not null :
                    row.Rows("installed").Any(version => version.Text("version") is { } release &&
                        In(actual, Path.Combine(prefix, "Cellar", name, release)));
                if (!owned) continue;
                if (row.Flag("pinned")) return new("brew");
                var type = cask ? "--cask" : "--formula";
                var query = Find("brew", "info", "--json=v2", type, target)!;
                return new("brew", At(query.Program, "upgrade", type, "--", target), async token =>
                    BrewVersion(ParseObject((await query.RunAsync(token)).RequireSuccess()), target, cask) ?? throw Unread("brew"));
            }
        return null;
    }
}
