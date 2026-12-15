using System.Text.Json.Nodes;

namespace Tcode.Host.Tests;

internal sealed class TemporaryCheckout : IAsyncDisposable
{
    internal DirectoryInfo Home { get; } = Directory.CreateTempSubdirectory("tcode-git-");
    internal string Root { get; }
    internal string Data { get; }
    internal HostRuntime Host { get; }
    internal SourceControlModule Module { get; } = new();
    internal SessionState Session { get; } = new("thread");

    internal TemporaryCheckout()
    {
        Root = Home.CreateSubdirectory("checkout").FullName;
        Data = Home.CreateSubdirectory("profile").FullName;
        Host = new HostRuntime(Data).Register(Module);
        Host.Projects["project"] = new JsonObject { ["id"] = "project", ["root"] = Root };
        Session.Meta["project_id"] = "project";
        Session.Meta["cwd"] = Root;
        Host.Sessions[Session.Id] = Session;
    }

    internal string FilePath(string path) => Path.Combine(Root, path);

    internal async Task InitializeAsync()
    {
        await Git("init", "--quiet", "--initial-branch=main");
        await Git("config", "user.name", "Tcode Tests");
        await Git("config", "user.email", "tests@example.invalid");
        await Git("config", "commit.gpgsign", "false");
        await Git("config", "core.autocrlf", "false");
        await File.WriteAllTextAsync(FilePath("file.txt"), "initial\n");
        await Git("add", "--", "file.txt");
        await Git("commit", "--quiet", "-m", "Initial commit");
    }

    internal Task<string> Git(params string[] args) => new GitProcess(Root, CancellationToken.None).ReadAsync(args);

    internal Task<JsonObject> Command(string name, JsonObject? parameters = null)
    {
        parameters ??= [];
        parameters["session_id"] = Session.Id;
        return Host.InvokeAsync(HostPeer.Local, "command", name, parameters);
    }

    internal async Task<JsonObject> Status()
    {
        var response = await Host.InvokeAsync(HostPeer.Local, "subscribe", "git_status", new() { ["session_id"] = Session.Id });
        return response["content"]?["status"]?.AsObject() ?? throw new InvalidOperationException(response.ToJsonString());
    }

    internal async Task<JsonObject> Diff(string scope = "working_tree", string? baseRef = null, bool ignore = false)
    {
        var response = await Host.InvokeAsync(HostPeer.Local, "query", "load_git_diff", new()
        {
            ["cwd"] = Session.Cwd, ["scope"] = scope, ["base"] = baseRef, ["ignore_whitespace"] = ignore
        });
        var result = response["content"]!.AsObject();
        if ((string?)result["error"] is { } error) throw new InvalidOperationException(error);
        return result;
    }

    public async ValueTask DisposeAsync()
    {
        await Host.DisposeAsync();
        Delete(Home);
    }

    internal static void Delete(DirectoryInfo root)
    {
        if (OperatingSystem.IsWindows())
        {
            var options = new EnumerationOptions
            {
                RecurseSubdirectories = true, AttributesToSkip = FileAttributes.ReparsePoint, IgnoreInaccessible = false
            };
            foreach (var file in root.EnumerateFiles("*", options))
                if (file.IsReadOnly) file.IsReadOnly = false;
        }
        root.Delete(recursive: true);
    }
}
