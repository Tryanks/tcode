using System.Globalization;
using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal static class PreviewRequests
{
    public static readonly IReadOnlyDictionary<string, (int Width, int Height)> Presets =
        new Dictionary<string, (int, int)>
        {
            ["iphone-se"] = (375, 667),
            ["iphone-xr"] = (414, 896),
            ["iphone-12-pro"] = (390, 844),
            ["iphone-14-pro-max"] = (430, 932),
            ["pixel-7"] = (412, 915),
            ["galaxy-s20-ultra"] = (412, 915),
            ["ipad-mini"] = (768, 1024),
            ["ipad-air"] = (820, 1180),
            ["ipad-pro-12-9"] = (1024, 1366),
            ["surface-pro-7"] = (912, 1368)
        };

    private static ProtocolException Invalid(string reason) => new("invalid_argument", reason);

    private static JsonObject Canvas(JsonObject arguments)
    {
        var orientation = Text(arguments["orientation"]) ?? "portrait";
        if (orientation is not ("portrait" or "landscape")) throw Invalid("Choose portrait or landscape.");
        if (arguments.Required("mode") == "fill") return new() { ["width"] = null, ["height"] = null };
        if (Text(arguments["mode"]) != "fixed") throw Invalid("Choose fill or fixed canvas mode.");
        int width, height;
        if (Text(arguments["preset"]) is string preset)
        {
            if (arguments["width"] is not null || arguments["height"] is not null)
                throw Invalid("Give one preset or a width and height.");
            if (!Presets.TryGetValue(preset, out var dimensions)) throw Invalid("Unknown device preset.");
            (width, height) = dimensions;
        }
        else
        {
            width = Integer(arguments, "width", 1, int.MaxValue);
            height = Integer(arguments, "height", 1, int.MaxValue);
        }
        if (orientation == "landscape") (width, height) = (height, width);
        return new() { ["width"] = width, ["height"] = height };
    }

    private static JsonObject Target(JsonObject args, bool required = true)
    {
        if (required && Text(args["ref"]) is null && Text(args["selector"]) is null)
            throw Invalid("Give a reference from preview_snapshot or a CSS selector.");
        return new() { ["ref"] = Text(args["ref"]), ["selector"] = Text(args["selector"]) };
    }

    private static JsonObject Scroll(JsonObject args)
    {
        if (args["deltaX"] is null && args["deltaY"] is null) throw Invalid("Give deltaX or deltaY.");
        var fields = Target(args, false);
        double Value(string name)
        {
            if (args[name] is null) return 0;
            if (double.TryParse(args[name]!.ToString(), NumberStyles.Float, CultureInfo.InvariantCulture, out var value)
                && double.IsFinite(value)) return value;
            throw Invalid($"{name} must be a finite number.");
        }
        fields["delta_x"] = Value("deltaX");
        fields["delta_y"] = Value("deltaY");
        return fields;
    }

    private static JsonObject Conditions(JsonObject args)
    {
        if (args["selector"] is null && args["text"] is null && args["urlIncludes"] is null)
            throw Invalid("Give selector, text or urlIncludes.");
        var timeout = Number(args["timeoutMs"], 15_000);
        if (timeout < 0) throw Invalid("A timeout cannot be negative.");
        return new()
        {
            ["selector"] = Text(args["selector"]), ["text"] = Text(args["text"]),
            ["url_includes"] = Text(args["urlIncludes"]), ["timeout_ms"] = Math.Min(timeout, int.MaxValue)
        };
    }

    public static JsonNode Build(string tool, JsonObject args)
    {
        static JsonObject Op(string name, JsonObject fields) => new() { [name] = fields };
        switch (tool)
        {
            case "preview_open":
                return Op("Open", new() { ["url"] = Text(args["url"]) });
            case "preview_navigate":
                return Op("Navigate", new() { ["url"] = args.Required("url") });
            case "preview_status":
                return "Status";
            case "preview_evaluate":
                return Op("Evaluate", new() { ["js"] = args.Required("js") });
            case "preview_click":
                return Op("Click", Target(args));
            case "preview_type":
                var field = Target(args);
                field["text"] = Text(args["text"]) ?? throw Invalid("Missing field text.");
                return Op("Type", field);
            case "preview_resize":
                return Op("Resize", Canvas(args));
            case "preview_press":
                var keys = Strings(args["modifiers"]).ToArray();
                if (keys.Any(m => m is not ("Alt" or "Control" or "Meta" or "Shift")))
                    throw Invalid("Only Alt, Control, Meta and Shift are valid modifiers.");
                return Op("Press", new()
                {
                    ["key"] = Text(args["key"]) ?? throw Invalid("Missing key."),
                    ["modifiers"] = TextList(keys)
                });
            case "preview_scroll":
                return Op("Scroll", Scroll(args));
            case "preview_wait_for":
                return Op("WaitFor", Conditions(args));
            case "preview_snapshot":
                return "Snapshot";
            case "preview_screenshot":
                if (args["ref"] is not null && Flag(args["fullPage"])) throw Invalid("Give either ref or fullPage.");
                return Op("Screenshot", new() { ["ref"] = Text(args["ref"]), ["full_page"] = Flag(args["fullPage"]) });
            default:
                throw Invalid("Unknown preview operation.");
        }
    }
}
