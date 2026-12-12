using System.Globalization;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node ComposerGoal(JsonNode goal)
    {
        bool compact = Design.Compact;
        string session = SessionId, status = Field(goal, "status"), objective = Field(goal, "objective");
        var control = SessionStatus?["goal_control"];
        bool enabled = !ViewOnly && !Flag(SessionStatus, "conversation_read_only") && control != null &&
            (Flag(control, "live") || SessionStatus?["running_turn"] == null && !Flag(SessionStatus, "stopping"));
        var (icon, color) = status switch
        {
            "active" => ("circle-dot", Design.Blue),
            "paused" => ("pause", Design.Muted),
            "complete" => ("circle-check", Design.Positive),
            _ => ("triangle-alert", Design.Warning)
        };
        float meta = compact ? 14 : 12;
        var header = Row(Design.Icon(icon, 12).Foreground(color),
            Text(L("composer.goal_header").Replace("%{status}", L("composer.goal_" + status))).FontSize(meta),
            Text(GoalUsage(goal)).FontSize(meta).MaxLines(1).MinWidth(0).Grow()).Gap(4).AlignItems(Align.Center).Foreground(Design.Muted);
        void Action(string name, string label, Action action) =>
            header.Add(Design.IconButton(name, L("composer.goal_" + label), action, 12, compact ? 44 : 20).Enabled(enabled));
        if (Flag(control, "pause") && status is "active" or "paused" or "blocked" or "usage_limited")
        {
            bool pause = status == "active";
            Action(pause ? "pause" : "play", pause ? "pause" : "resume", () =>
                Command("set_goal", new() { ["session_id"] = session, ["status"] = pause ? "paused" : "active" }));
        }
        Action("pencil", "edit", () =>
        {
            var draft = CurrentMessageDraft();
            string command = "/goal " + objective;
            UpdateMessageText(session, draft, command);
            window.Post(() =>
            {
                if (SessionId != session || draft.Editor is not { IsMounted: true } editor) return;
                editor.Select("/goal ".Length, command.Length);
                if (!compact) editor.Focus();
            });
        });
        Action("close", "clear", () => Command("clear_goal", new() { ["session_id"] = session }));
        var strip = Column(header, Text(objective).FontSize(compact ? 16 : 14).LineHeight(compact ? 24 : 20).Wrap().MaxLines(3))
            .Padding(4, 0).Gap(2).AlignItems(Align.Stretch).TestId("goal-strip");
        if (status != "complete" && Field(goal, "last_check") is { Length: > 0 } reason)
            strip.Add(Text(L("composer.goal_last_check").Replace("%{reason}", reason)).FontSize(meta)
                .LineHeight(compact ? 20 : 16).Foreground(Design.Muted).Wrap().MaxLines(2));
        return strip.ContextMenu(MenuFlyoutItem(L("chat.copy_text"), async () =>
        {
            if (window.Clipboard is { } clipboard) await clipboard.SetTextAsync(objective);
        }));
    }

    private string GoalUsage(JsonNode goal)
    {
        var parts = new List<string>();
        if ((long?)goal["time_used_secs"] is > 0 and var seconds)
            parts.Add(seconds < 60 ? L("time.duration_seconds").Replace("%{seconds}", seconds.ToString(CultureInfo.InvariantCulture))
                : TurnDuration(seconds * 1000));
        if ((long?)goal["token_budget"] is { } budget)
            parts.Add(L("composer.goal_tokens_of_budget").Replace("%{used}", Tokens((long?)goal["tokens_used"] ?? 0))
                .Replace("%{budget}", Tokens(budget)));
        else if ((long?)goal["tokens_used"] is > 0 and var used)
            parts.Add(L("composer.goal_tokens").Replace("%{used}", Tokens(used)));
        if ((long?)goal["checks"] is > 0 and var checks)
            parts.Add(L("composer.goal_checks").Replace("%{count}", checks.ToString(CultureInfo.InvariantCulture)));
        return string.Join(" · ", parts);

        static string Tokens(long count) => count switch
        {
            < 1000 => count.ToString(CultureInfo.InvariantCulture),
            < 10000 => (count / 1000d).ToString("0.#", CultureInfo.InvariantCulture) + "k",
            < 1000000 => (count / 1000d).ToString("0", CultureInfo.InvariantCulture) + "k",
            _ => (count / 1000000d).ToString("0.#", CultureInfo.InvariantCulture) + "m"
        };
    }
}
