using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    internal static double? UsageTarget(long remaining, long minutes, long reserveHours)
    {
        if (remaining <= 0 || minutes <= 0 || reserveHours < 0) return null;
        double length = minutes * 60d;
        double budget = length - reserveHours * 3600d;
        return budget <= 0 ? null : Math.Clamp((length - remaining) * 100 / budget, 0, 100);
    }

    private static double? UsageTarget(JsonNode? kind, long remaining)
    {
        if (kind is JsonObject other) return UsageTarget(remaining, (long?)other["other"]?["minutes"] ?? 0, 0);
        return (string?)kind switch
        {
            "five_hour" => UsageTarget(remaining, 300, (long?)DevicePreferences.Read("five_hour_usage_spent_before_reset_hours") ?? 1),
            "weekly" => UsageTarget(remaining, 10080, (long?)DevicePreferences.Read("weekly_usage_spent_before_reset_hours") ?? 5),
            _ => null
        };
    }

    internal static string? PaceLabel(double used, double? target) =>
        target == null || used >= 100 ? null : used - target > 5 ? "ahead" : used - target < -5 ? "under" : "even";

    private static Node WithPace(Node bar, double? target) => target is double position
        ? new PaceMeter(bar, (float)position / 100).AlignSelf(Align.Stretch) : bar;

    private sealed class PaceMeter : Layout
    {
        private readonly float position;
        internal PaceMeter(Node bar, float position)
        {
            this.position = position;
            AddChild(bar);
            AddChild(Stack().Background(Design.Ink));
        }

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            var size = children[0].Measure(constraints);
            children[0].Place(0, 0);
            children[1].Measure(new Constraints(2, 2, size.Height, size.Height));
            children[1].Place(Math.Max(0, size.Width - 2) * position, 0);
            return size;
        }
    }
}
