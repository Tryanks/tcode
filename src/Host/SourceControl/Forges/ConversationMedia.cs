using System.Text.Json.Nodes;

namespace Tcode.Host.Forges;

internal sealed class ConversationMedia
{
    private const int CharacterLimit = 4 * 1024 * 1024;
    private readonly List<Page> recent = [];

    private sealed record Page(PullKey Key, string Account, bool Replies, string[] Bodies, HashSet<string> Avatars)
    {
        public long Expires { get; } = Wire.Now + 60_000;
        public int Length { get; } = Bodies.Sum(s => s.Length) + Avatars.Sum(s => s.Length);
    }

    internal void Remember(PullKey key, string account, string kind, JsonObject discussion)
    {
        var comments = discussion["comments"].Rows().Concat(discussion["threads"].Rows().SelectMany(t => t["comments"].Rows()));
        if (discussion["description"] is JsonObject description) comments = comments.Prepend(description);
        var bodies = new List<string>();
        var avatars = new HashSet<string>(StringComparer.Ordinal);
        foreach (var entry in comments)
        {
            if (entry.Field("body") is { } body && body.Contains("https://", StringComparison.OrdinalIgnoreCase)) bodies.Add(body);
            if (kind is "github" or "gitlab" or "forgejo" or "gitea" &&
                entry["author"].Field("avatar_url") is { } avatar) avatars.Add(avatar);
        }
        if (kind is "github" or "gitlab")
            foreach (var reviewer in discussion["reviewers"].Rows())
                if (reviewer.Field("avatar_url") is { } url) avatars.Add(url);
        var page = new Page(key, account, discussion["description"] == null, [.. bodies], avatars);
        lock (recent)
        {
            recent.RemoveAll(old => old.Expires <= Wire.Now || !page.Replies && !old.Replies && old.Key == key && old.Account == account);
            recent.Add(page);
            var size = recent.Sum(item => item.Length);
            while (recent.Count > 64 || recent.Count > 1 && size > CharacterLimit)
            {
                size -= recent[0].Length;
                recent.RemoveAt(0);
            }
        }
    }

    internal bool Names(PullKey key, string account, string url, bool avatarOnly)
    {
        lock (recent)
            return recent.Any(item => item.Expires > Wire.Now && item.Key == key && item.Account == account &&
                (item.Avatars.Contains(url) || !avatarOnly && item.Bodies.Any(body => body.Contains(url, StringComparison.Ordinal))));
    }
}
