using System.Text.Json.Nodes;
using static Tcode.Host.McpInput;

namespace Tcode.Host;

internal static class McpPullRequests
{
    public const string Instructions =
        "Link every PR and every stack layer you create or work on immediately. List and link missing PRs " +
        "before finishing. Do not link background mentions. Report linking failures.";

    private static JsonObject Target() => Parameters(
        May("url", Word),
        May("repository", Word),
        May("number", Whole),
        May("host", Word));

    public static IReadOnlyList<McpTool> Tools { get; } =
    [
        new("link_pull_request",
            "Register every PR you create or work on for this thread, including every layer of a stack, " +
            "immediately. Pass a URL or repository plus number. An existing link is preserved and succeeds " +
            "with alreadyLinked=true.",
            Target()),
        new("unlink_pull_request",
            "Unlink a PR from this thread. A layer of a stack stays unlinked, even when found in the stack " +
            "again, until explicitly linked again. Pass a URL or repository plus number.",
            Target()),
        new("list_thread_pull_requests",
            "List this thread's visible linked PRs, their source, last known state and stack position. This " +
            "reads stored state without asking {hosts}. Before finishing PR work, list and link anything " +
            "missing.",
            Parameters()),
        new("watch_pull_request",
            "Have Tcode watch an open pull request for this thread, linking it first if needed. Tcode checks " +
            "it every two minutes and wakes you with a message when a check fails, the required checks pass, " +
            "someone else comments or reviews, or the branch starts to conflict with its base. Tcode also " +
            "wakes you once when the pull request merges or closes, then the watch ends. Use this to monitor " +
            "or babysit a pull request instead of polling, sleeping, or running a watcher. Only comments " +
            "posted after this call wake you, so handle the existing ones first, then end your turn. A wake " +
            "is news, not a merge decision: check readiness yourself before merging. When you hand the work " +
            "back to the user, call unwatch_pull_request first. Watching ends when the pull request merges " +
            "or closes, when its thread settles or is archived, when Tcode fails to read it 8 times in a row " +
            "(a host rate limit only delays it), or when you call unwatch_pull_request. When the user stops " +
            "this thread or pauses its monitoring, monitoring pauses with its notification baseline retained " +
            "and resumes with an immediate catch-up when the user resumes it or the next turn starts. Calls " +
            "made while paused are accepted and remain paused until then. Unsettle the thread before " +
            "starting a new watch. A subagent cannot watch: its parent thread owns the pull request.",
            Target()),
        new("unwatch_pull_request",
            "Stop Tcode from watching a pull request for this thread. The pull request stays linked. Pass " +
            "the URL, or repository plus number.",
            Target())
    ];
}
