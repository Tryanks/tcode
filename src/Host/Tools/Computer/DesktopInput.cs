using System.Globalization;
using System.Runtime.InteropServices;
using System.Text.Json.Nodes;
using Meziantou.Framework.Imaging;
using Meziantou.Framework.Imaging.Formats;
using static Tcode.Host.ToolValues;

namespace Tcode.Host.Computer;

internal readonly record struct KeyChord(string Key, bool Command, bool Control, bool Alt, bool Shift, bool Function)
{
    public static KeyChord Parse(JsonNode? input)
    {
        bool command = false, control = false, alt = false, shift = false, function = false;
        string? key = null;
        foreach (var item in Strings(input).SelectMany(part => part.Split('+', StringSplitOptions.RemoveEmptyEntries |
            StringSplitOptions.TrimEntries)).Select(part => part.ToLowerInvariant()))
        {
            switch (item)
            {
                case "cmd" or "command" or "meta": command = true; break;
                case "ctrl" or "control": control = true; break;
                case "alt" or "option": alt = true; break;
                case "shift": shift = true; break;
                case "fn" or "function": function = true; break;
                default:
                    if (key != null) throw DesktopInput.Invalid("A chord accepts one non-modifier key.");
                    key = item;
                    break;
            }
        }
        return new(key ?? throw DesktopInput.Invalid("A key name is required."), command, control, alt, shift, function);
    }
}

internal sealed record DesktopInput(string Kind, UiNode? Target, ScreenPoint? Point, string Button, int ClickCount,
    string Value, KeyChord? Chord, double ScrollX, double ScrollY, ScreenPoint[] Path)
{
    internal static ProtocolException Invalid(string message) => new("invalid_action", message);
    internal static ProtocolException Stale() => new("stale_target", "The target changed. Observe the window again.");

    public string Summary => Target == null ? Kind :
        $"{Kind} {Target.Id} {Target.Role} {UiNode.Quote(Target.Title, 160)}";

    public static DesktopInput Parse(DesktopObservation previous, JsonObject action)
    {
        static double NumberAt(JsonNode? input, double? fallback = null)
        {
            if (input == null && fallback != null) return fallback.Value;
            if (double.TryParse(input?.ToString(), NumberStyles.Float, CultureInfo.InvariantCulture, out var v) &&
                double.IsFinite(v) && v is >= int.MinValue and <= int.MaxValue) return v;
            throw Invalid("Expected a finite coordinate or scroll delta.");
        }
        var kind = action.Required("action");
        var target = Text(action["ref"]) is string id ? previous.Tree.Element(id) : null;
        if (target is { Enabled: false }) throw Invalid("The element is disabled.");
        if (target is { Protected: true }) throw Invalid("The element is protected.");
        if (target == null && kind is "press" or "set_text") throw Invalid($"{kind} requires an element ref.");
        ScreenPoint? point = action["x"] != null || action["y"] != null
            ? new(NumberAt(action["x"]), NumberAt(action["y"]))
            : target is { Frame.HasArea: true } ? target.Frame.Center : null;
        if (point == null && kind is "move_mouse" or "click" && target == null)
            throw Invalid("Choose an element or screen coordinate.");
        var path = new List<ScreenPoint>();
        if (kind == "drag")
        {
            foreach (var pair in (action["path"] as JsonArray) ?? [])
            {
                if (pair is not JsonArray { Count: 2 } xy) throw Invalid("A drag path consists of [x,y] pairs.");
                path.Add(new(NumberAt(xy[0]), NumberAt(xy[1])));
            }
            if (path.Count < 2) throw Invalid("A drag path needs at least two points.");
            point = path[0];
        }
        if (kind == "scroll") point ??= previous.Window.Frame.Center;
        if (kind is "set_text" or "type_text" && Text(action["text"]) == null) throw Invalid($"{kind} requires text.");
        var input = new DesktopInput(kind, target, point, Text(action["button"]) ?? "left",
            Integer(action, "click_count", 1, 32, 1), Text(action["text"]) ?? "",
            kind == "keypress" ? KeyChord.Parse(action["keys"]) : null, NumberAt(action["scroll_x"], 0),
            NumberAt(action["scroll_y"], 0), path.ToArray());
        input.Validate(previous.Window);
        return input;
    }

    public void Validate(WindowRoot window)
    {
        if (window.Pid == Environment.ProcessId) throw Invalid("The Tcode host cannot target itself.");
        if (Point.HasValue && !window.Frame.Contains(Point.Value) || Path.Any(p => !window.Frame.Contains(p)))
            throw Invalid("Coordinates must be inside the observed window.");
    }

    public void RequireCurrent(UiNode live)
    {
        if (Target == null || live.Signature != Target.Signature || !live.Enabled || live.Protected ||
            Target.Frame.HasArea && !Target.Frame.Intersects(live.Frame)) throw Stale();
    }
}

internal sealed record ActionResult(string Outcome, string Message, string Delivery)
{
    public static ActionResult Done(string text) => new("worked", text, "ax");
    public static ActionResult Posted(string text, string mechanism) => new("unknown", text, mechanism);
    public static ActionResult Failed(string text) => new("didnt", text, "none");
}

internal interface IDesktopSurface
{
    IReadOnlyList<WindowRoot> Windows(CancellationToken cancel, int? processId = null);
    UiNode Observe(WindowRoot root, CancellationToken cancel);
    byte[] Capture(WindowRoot root);
    ActionResult Perform(WindowRoot root, DesktopInput input, CancellationToken cancel);
    void Feedback(WindowRoot root, ScreenPoint? from, ScreenPoint to, bool immediate, CancellationToken cancel);
}

internal static class DesktopPixels
{
    public static void Validate(int width, int height)
    {
        if (width <= 0 || height <= 0 || (long)width * height > 64 * 1024 * 1024)
            throw new ProtocolException("capture_failed", "Invalid or excessively large window frame.");
    }

    public static unsafe byte[] Encode(nint pixels, int width, int height)
    {
        Validate(width, height);
        if (pixels == 0) throw new ProtocolException("capture_failed", "The platform returned no window content.");
        using var raster = new Image<Bgra32>(width, height);
        raster.Frames[0].ProcessPixelRows(rows =>
        {
            for (int y = 0; y < height; y++)
            {
                Span<byte> target = MemoryMarshal.AsBytes(rows.GetRowSpan(y));
                new ReadOnlySpan<byte>((byte*)pixels + y * width * 4, width * 4).CopyTo(target);
                for (int i = 3; i < target.Length; i += 4) target[i] = 255;
            }
        });
        using var stream = new MemoryStream();
        raster.Frames[0].Save(stream, new PngEncoder { MetadataHandling = MetadataHandling.Strip });
        return stream.ToArray();
    }

    public static IEnumerable<ScreenPoint> Motion(ScreenPoint? from, ScreenPoint to, bool immediate)
    {
        if (!immediate && from is { } first)
        {
            double length = double.Hypot(to.X - first.X, to.Y - first.Y);
            int frames = (int)Math.Clamp(Math.Sqrt(length) * 0.7, 1, 24);
            for (int i = 1; i < frames; i++)
            {
                double t = (double)i / frames;
                double eased = t * t * (3 - 2 * t);
                yield return new(first.X + (to.X - first.X) * eased, first.Y + (to.Y - first.Y) * eased);
            }
        }
        yield return to;
    }
}
