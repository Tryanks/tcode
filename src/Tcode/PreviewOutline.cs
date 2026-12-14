using System.Text;
using System.Text.Json.Nodes;

namespace Tcode;

// Web views provide live DOM properties. The same C# projection is used on every
// platform for both the outline and the target returned by an action.
internal static class PreviewOutline
{
    private readonly struct Element(JsonNode node)
    {
        private string Field(string key) => (string?)node[key] ?? "";
        private bool Flag(string key) => (bool?)node[key] == true;
        private string Tag => Field("tag");
        private string Type => Field("type");
        internal string Reference => Field("ref");
        internal string Text => Field("text");
        internal int Depth => Math.Clamp((int?)node["depth"] ?? 0, 0, 128);

        internal string Role
        {
            get
            {
                var role = Field("role").Split(' ', 2)[0];
                if (role is "none" or "presentation") return "";
                if (role is not ("" or "generic")) return role;
                return Tag switch
                {
                    "a" or "area" when node["href"] != null => "link",
                    "button" or "summary" => "button",
                    "input" => Type switch
                    {
                        "button" or "submit" or "reset" or "image" or "file" or "color" => "button",
                        "checkbox" or "radio" => Type,
                        "range" => "slider",
                        "number" => "spinbutton",
                        "search" when !Flag("list") => "searchbox",
                        "hidden" => "",
                        _ => Flag("list") ? "combobox" : "textbox"
                    },
                    "textarea" => "textbox",
                    "select" => Flag("many") ? "listbox" : "combobox",
                    "img" when (string?)node["alt"] != "" => "img",
                    "h1" or "h2" or "h3" or "h4" or "h5" or "h6" => "heading",
                    "ol" or "ul" or "menu" => "list",
                    "li" => "listitem",
                    "nav" => "navigation",
                    "header" when !Flag("nested") => "banner",
                    "footer" when !Flag("nested") => "contentinfo",
                    "section" when Field("label") != "" => "region",
                    "aside" => "complementary",
                    "tr" => "row",
                    "td" => "cell",
                    "th" => Field("scope") == "row" ? "rowheader" : "columnheader",
                    "details" or "fieldset" => "group",
                    "progress" => "progressbar",
                    "hr" => "separator",
                    "iframe" or "article" or "dialog" or "form" or "main" or "table" or "meter" or "option" => Tag,
                    _ when Flag("editable") => "textbox",
                    _ when Flag("clickable") => "generic",
                    _ => ""
                };
            }
        }

        internal string Name(string role)
        {
            if (Field("label") is { Length: > 0 } label) return label;
            if (Tag == "input" && Type is "button" or "submit" or "reset")
                return Field("value") is { Length: > 0 } caption ? caption : Type switch { "submit" => "Submit", "reset" => "Reset", _ => "" };
            if (Field("alt") is { Length: > 0 } alt) return alt;
            if (role is "button" or "link" or "heading" or "option" or "tab" or "menuitem" or "menuitemcheckbox"
                or "menuitemradio" or "treeitem" or "cell" or "columnheader" or "rowheader" or "checkbox"
                or "radio" or "switch" or "tooltip" or "generic" && Field("content") is { Length: > 0 } text) return text;
            return Field("title") is { Length: > 0 } title ? title : Field("placeholder");
        }

        internal string Value(string role) => role switch
        {
            "link" => Field("href"),
            "textbox" or "searchbox" or "listbox" or "combobox" or "slider" or "progressbar"
                or "meter" or "spinbutton" => Field("value"),
            _ => ""
        };

        internal void State(StringBuilder result, string role)
        {
            if (role == "heading")
            {
                var level = Field("level");
                if (level.Length == 0 && Tag is ['h', >= '1' and <= '6']) level = Tag[1..];
                if (level.Length > 0) result.Append(" level=").Append(level);
            }
            result.Append(Field("checked") switch
            {
                "true" => " checked", "mixed" => " mixed", "false" => " unchecked", _ => ""
            });
            if (node["expanded"] != null) result.Append(Flag("expanded") ? " expanded" : " collapsed");
            if (Flag("selected")) result.Append(" selected");
            if (Flag("disabled")) result.Append(" disabled");
            if (Flag("required")) result.Append(" required");
            if (Flag("readonly")) result.Append(" readonly");
            if (Flag("focused")) result.Append(" focused");
            if (role == "generic") result.Append(" clickable");
        }
    }

    internal static JsonObject Describe(JsonNode target)
    {
        var element = new Element(target);
        var role = element.Role;
        return new() { ["ref"] = element.Reference, ["role"] = role, ["name"] = element.Name(role) };
    }

    private static string Quote(string text) => "\"" + text.Replace("\\", "\\\\").Replace("\"", "\\\"")
        .Replace("\n", "\\n").Replace("\r", "\\r").Replace("\t", "\\t") + "\"";

    internal static JsonObject Format(JsonObject snapshot)
    {
        var outline = new StringBuilder();
        int lines = 0, skipBelow = -1;
        Span<int> parents = stackalloc int[130];
        if (snapshot.Remove("nodes", out var nodes) && nodes is JsonArray array)
        {
            foreach (var row in array)
            {
                if (row is null) continue;
                var element = new Element(row);
                int depth = element.Depth;
                if (skipBelow >= 0 && depth > skipBelow) continue;
                skipBelow = -1;
                string role = element.Role;
                int indent = parents[depth];
                parents[depth + 1] = indent;
                if (role.Length == 0 && element.Text.Length == 0) continue;
                if (lines++ > 0) outline.Append('\n');
                outline.Append(' ', indent * 2);
                if (role.Length == 0)
                {
                    outline.Append("text ").Append(Quote(element.Text));
                    continue;
                }
                parents[depth + 1] = indent + 1;
                var name = element.Name(role);
                var value = element.Value(role);
                outline.Append('@').Append(element.Reference).Append(' ').Append(role);
                if (name.Length > 0) outline.Append(' ').Append(Quote(name));
                if (value.Length > 0 && value != name) outline.Append(" value=").Append(Quote(value));
                element.State(outline, role);
                if (role is "button" or "link" or "heading" or "img" or "textbox" or "searchbox" or "checkbox"
                    or "radio" or "switch" or "slider" or "spinbutton" or "combobox" or "option" or "menuitem"
                    or "menuitemcheckbox" or "menuitemradio" or "tab" or "progressbar" or "meter" or "separator")
                    skipBelow = depth;
                else if (element.Text.Length > 0 && element.Text != name) outline.Append(' ').Append(Quote(element.Text));
            }
        }
        snapshot["outline"] = outline.ToString();
        snapshot["elements"] = lines;
        return snapshot;
    }
}
