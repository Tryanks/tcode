using System.ComponentModel;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Text.Json.Serialization.Metadata;

namespace Tcode;

internal sealed partial class GitHubReviews(string directory)
{
    internal const int PageSize = 20;

    internal sealed record Repository(string FullName, string DefaultBranch);
    internal sealed record User(string Login);
    internal sealed record Branch(string Label, string Sha);
    internal sealed record Pull(int Number, string Title, User? User, string? Body, string State,
        bool Draft, Branch Head, Branch Base, DateTimeOffset? MergedAt, int ChangedFiles, int Additions, int Deletions)
    {
        public string Status => MergedAt.HasValue ? "Merged" : State == "closed" ? "Closed" : Draft ? "Draft" : "Open";
    }

    internal sealed record FileChange(string Filename, string Status, int Additions, int Deletions, string? Patch);
    internal sealed record Comment(User? User, string? Body, string? State, string? Path, int? Line,
        DateTimeOffset? SubmittedAt, DateTimeOffset? CreatedAt)
    {
        public DateTimeOffset? Time => SubmittedAt ?? CreatedAt;
    }

    internal enum Verdict { Comment, Approve, RequestChanges }

    private sealed record CreatePull(string Head, string Base, string Title, string Body, bool Draft);
    private sealed record SubmitReview(string Event, string CommitId, string Body);

    [JsonSourceGenerationOptions(PropertyNamingPolicy = JsonKnownNamingPolicy.SnakeCaseLower)]
    [JsonSerializable(typeof(Repository))]
    [JsonSerializable(typeof(Pull))]
    [JsonSerializable(typeof(Pull[]))]
    [JsonSerializable(typeof(FileChange[]))]
    [JsonSerializable(typeof(Comment))]
    [JsonSerializable(typeof(Comment[]))]
    [JsonSerializable(typeof(CreatePull))]
    [JsonSerializable(typeof(SubmitReview))]
    private sealed partial class GitHubJson : JsonSerializerContext;

    private static GitHubJson Json => GitHubJson.Default;

    private async Task<T> Api<T>(string endpoint, JsonTypeInfo<T> response, CancellationToken token, string? payload = null)
    {
        string[] arguments = payload is null
            ? ["api", endpoint, "--hostname", "github.com"]
            : ["api", endpoint, "--hostname", "github.com", "--method", "POST", "--input", "-"];
        try
        {
            var output = await WorkspaceCommand.Run(directory, "gh", arguments, token, payload).ConfigureAwait(false);
            return JsonSerializer.Deserialize(output, response) ?? throw new InvalidDataException("GitHub returned no data.");
        }
        catch (Win32Exception ex) when (ex.NativeErrorCode == 2)
        {
            throw new IOException("Install GitHub CLI and sign in with gh auth login on the host.", ex);
        }
    }

    public Task<Repository> Resolve(CancellationToken token) =>
        Api("repos/{owner}/{repo}", Json.Repository, token);

    public Task<Pull[]> List(Repository repo, bool closed, int page, CancellationToken token) =>
        Api($"repos/{repo.FullName}/pulls?state={(closed ? "closed" : "open")}&per_page={PageSize}&page={page}", Json.PullArray, token);

    public Task<Pull> Details(Repository repo, int number, CancellationToken token) =>
        Api($"repos/{repo.FullName}/pulls/{number}", Json.Pull, token);

    public async Task<FileChange[]> Files(Repository repo, Pull pull, int page, CancellationToken token)
    {
        var files = await Api($"repos/{repo.FullName}/pulls/{pull.Number}/files?per_page={PageSize}&page={page}", Json.FileChangeArray, token);
        EnsureCurrent(pull, await Details(repo, pull.Number, token));
        return files;
    }

    public Task<Comment[]> Discussion(Repository repo, int number, int kind, int page, CancellationToken token)
    {
        var path = kind switch
        {
            0 => $"issues/{number}/comments",
            1 => $"pulls/{number}/reviews",
            2 => $"pulls/{number}/comments",
            _ => throw new ArgumentOutOfRangeException(nameof(kind))
        };
        return Api($"repos/{repo.FullName}/{path}?per_page={PageSize}&page={page}", Json.CommentArray, token);
    }

    public Task<Pull> Create(Repository repo, string head, string target, string title, string body, bool draft, CancellationToken token) =>
        Api($"repos/{repo.FullName}/pulls", Json.Pull, token,
            JsonSerializer.Serialize(new CreatePull(head, target, title, body, draft), Json.CreatePull));

    public async Task Publish(Repository repo, Pull pull, Verdict verdict, string message, CancellationToken token)
    {
        var current = await Details(repo, pull.Number, token);
        var payload = ReviewBody(pull, current, verdict, message);
        await Api($"repos/{repo.FullName}/pulls/{pull.Number}/reviews", Json.Comment, token, payload);
    }

    private static void EnsureCurrent(Pull shown, Pull current)
    {
        if (shown.Number != current.Number || shown.Head.Sha != current.Head.Sha || shown.Base != current.Base)
            throw new InvalidOperationException("This pull request changed. Refresh and inspect the latest changes first.");
    }

    internal static string ReviewBody(Pull shown, Pull current, Verdict verdict, string message)
    {
        EnsureCurrent(shown, current);
        if (current.State != "open")
            throw new InvalidOperationException("This pull request has closed.");
        if (verdict != Verdict.Approve && string.IsNullOrWhiteSpace(message))
            throw new InvalidOperationException("Add a review message.");
        string action = verdict switch
        {
            Verdict.Comment => "COMMENT",
            Verdict.Approve => "APPROVE",
            Verdict.RequestChanges => "REQUEST_CHANGES",
            _ => throw new ArgumentOutOfRangeException(nameof(verdict))
        };
        return JsonSerializer.Serialize(new SubmitReview(action, shown.Head.Sha, message), Json.SubmitReview);
    }
}
