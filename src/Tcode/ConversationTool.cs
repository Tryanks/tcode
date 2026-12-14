using System.Text.Json.Nodes;

namespace Tcode;

public sealed partial class Workspace
{
    internal sealed record ToolHeading(string Verb, string Icon, string Argument, string Name = "", string Family = "tool");

    private static (string Server, string Tool) ToolName(JsonNode data)
    {
        string name = Field(data, "name");
        var parts = name.StartsWith("mcp__", StringComparison.Ordinal) ? name[5..].Split("__", 2) : name.Split('/', 2);
        return parts.Length == 2 ? (parts[0], parts[1]) : (Field(data, "server"), name);
    }

    private static string Subject(JsonNode? data, params ReadOnlySpan<string> keys)
    {
        foreach (string key in keys)
            if (data is JsonObject obj && obj[key] is JsonValue value && !string.IsNullOrWhiteSpace(value.ToString()))
                return value.ToString();
        return "";
    }

    internal static ToolHeading DescribeTool(ConversationEntry entry)
    {
        var data = entry.Data;
        if (entry.Kind == "command_execution") return new("run", "square-terminal", Field(data, "command"));
        if (entry.Kind == "web_search") return new("search_web", "globe", Field(data, "query"));
        var family = data["family"];
        switch (Field(family, "type"))
        {
            case "read":
                return data["image_reads"] is JsonArray { Count: > 0 }
                    ? new("view", "image", Field(family, "path"), Family: "read")
                    : new("read", "file-text", Field(family, "path"), Family: "read");
            case "search":
                var (verb, icon) = Field(family, "scope") switch
                {
                    "files" => ("find", "folder-open"),
                    "entries" => ("list", "folder"),
                    _ => ("search", "search")
                };
                return new(verb, icon, Subject(family, "pattern", "path", "glob"), Family: "search");
            case "question" when Elements(family?["questions"]).FirstOrDefault() is { } question:
                return new("ask", "message-square", Field(question, "question"));
            case "fetch": return new("fetch", "globe", Field(family, "url"));
            case "web_search": return new("search_web", "globe", Field(family, "query"));
            case "load_tools": return new("load_tools", "search", Field(family, "query"));
            case "skill": return new("skill", "puzzle", Field(family, "name"));
            case "wait": return new("wait", "hourglass", Field(family, "duration_ms"));
            case "image_generation": return new("generate_image", "image", Field(family, "prompt"));
            case "review":
                string review = Field(data, "status") switch
                {
                    "in_progress" => "review", "completed" => "review_approved", _ => "review_denied"
                };
                return new(review, "badge-check", Field(family, "action"));
        }
        var input = data["input"] as JsonObject;
        var (server, tool) = ToolName(data);
        if (server is "node_repl" or "cua_repl")
        {
            if (tool == "js_reset") return new("reset_script", "monitor", "", Family: "computer");
            if (tool == "js" && input?["code"] is JsonValue)
                return new("script", "monitor", Field(input, "title"), Family: "computer");
        }
        if (server == "tcode_computer_use" && DescribeDesktop(tool, input) is { } desktop) return desktop;
        if (server == "tcode_preview" && DescribePreview(tool, input) is { } preview) return preview;
        if (server == "tcode_control" && DescribeThread(tool, input) is { } thread) return thread;
        if (server == "tcode_visualize" && tool == "visualize") return new("visualize", "image", Field(input, "title"));
        return new("call", "wrench", ToolArgument(data["input"]), Field(data, "name"));
    }

    private static ToolHeading? DescribeDesktop(string tool, JsonObject? input)
    {
        string action = tool switch
        {
            "find_roots" => "find_windows",
            "observe_ui" when input != null => "observe",
            "search_ui" when input != null => "search",
            "read_text" when input != null => "read",
            "expand_ui" when input?["ref"] != null => "expand",
            "inspect_ui" when input?["ref"] != null => "inspect",
            "wait_for" when input?["state_id"] != null => "wait_for",
            "act_ui" when input?["actions"] is JsonArray => "act",
            _ => ""
        };
        if (action.Length == 0) return null;
        string argument = Subject(input, "text", "ref", "app", "title", "role", "root", "pid");
        if (action == "act" && input?["actions"] is JsonArray { Count: 1 } steps)
        {
            var step = steps[0];
            action = Field(step, "action") switch
            {
                "press" or "click" or "set_text" or "keypress" or "scroll" or "drag" or "move_mouse" => Field(step, "action"),
                "type_text" => "type",
                _ => action
            };
            argument = action == "keypress" ? string.Join("+", Elements((step as JsonObject)?["keys"])) :
                Subject(step, "text", "ref", "direction", "button");
        }
        return new(action, "monitor", argument, Family: "computer");
    }

    private static ToolHeading? DescribePreview(string tool, JsonObject? input)
    {
        var handle = Subject(input, "ref", "selector");
        string verb = tool switch
        {
            "preview_open" when input != null => "open",
            "preview_navigate" when input?["url"] != null => "open",
            "preview_status" => "check_page",
            "preview_snapshot" => "snapshot",
            "preview_screenshot" => "screenshot",
            "preview_click" when handle.Length > 0 => "click",
            "preview_type" when handle.Length > 0 && input?["text"] != null => "type",
            "preview_press" when input?["key"] != null => "keypress",
            "preview_scroll" when input != null => "scroll",
            "preview_wait_for" when input != null => "wait_for",
            "preview_resize" when input?["mode"] != null => "resize",
            "preview_evaluate" when input?["js"] != null => "evaluate",
            _ => ""
        };
        if (verb.Length == 0) return null;
        var argument = Subject(input, "url", "ref", "selector", "text", "key", "mode", "direction");
        return new(verb, verb == "screenshot" ? "image" : "globe", argument, Family: "computer");
    }

    private static ToolHeading? DescribeThread(string tool, JsonObject? input)
    {
        string verb = tool switch
        {
            "search_in_item" => "search", "get_thread" => "look_up", "send_message" => "message",
            "start_thread_on_machine" => "start_thread", "control_thread" => "update_threads",
            "respond_approval" => "approve", "report_result" => "report",
            "outline" or "read" or "search" or "list_threads" or "list_machines" or "start_thread" or
                "update_threads" or "notify_when" or "settle_self" => tool,
            _ => ""
        };
        if (verb.Length == 0) return null;
        return new(verb, "message-square", Subject(input, "title", "query", "message", "thread_id", "machine", "action"));
    }
}
