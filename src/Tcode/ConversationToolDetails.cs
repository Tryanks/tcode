using System.Text.Json;
using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node? ToolDetails(ConversationEntry entry, Func<string> output, List<MenuEntry> menu)
    {
        var data = entry.Data;
        var family = data["family"] as JsonObject;
        var input = data["input"] as JsonObject;
        var (server, tool) = ToolName(data);
        var rows = new List<Node>();
        void AddCopy(string key, string text)
        {
            if (text.Length == 0) return;
            menu.Add(MenuFlyoutItem(L(key), () =>
            {
                if (window.Clipboard is { } clipboard) _ = clipboard.SetTextAsync(text);
            }));
        }
        void FieldRow(string source, string? label = null, string? copy = null, Action? open = null)
        {
            if (source.Length == 0) return;
            if (label != null) rows.Add(Text(L(label)).Color(Design.Muted).FontSize(12));
            Node text = open == null ? Text(source).Wrap().Selectable() : ToolLink(source, open);
            if (copy == null) { rows.Add(text); return; }
            AddCopy(copy, source);
            rows.Add(Row(text.Grow().MinWidth(0), CopyMessage(() => source, label: copy)).AlignItems(Align.Start).Gap(6));
        }
        void FileRow(string path)
        {
            if (path.Length == 0) return;
            FieldRow(path, copy: "chat.copy_path", open: () => _ = OpenMessageLink(path));
        }
        void Script(string code)
        {
            if (code.Length == 0) return;
            AddCopy("tools.copy_code", code);
            rows.Add(ChatDisclosure(L("tools.code_lines").Replace("%{count}", LineCount(code).ToString()),
                () => CodeFence(new HighlightedCode(code, "javascript"), code, this)));
        }
        void BrowserLink(string url, string? title = null)
        {
            if (!Uri.TryCreate(url, UriKind.Absolute, out var uri) || uri.Scheme is not ("https" or "http")) return;
            AddCopy("tools.copy_url", url);
            rows.Add(ToolLink(string.IsNullOrWhiteSpace(title) ? url : title, () => OpenDestination(url)).ToolTip(url));
        }
        void Caption(string key, int count) => rows.Add(Text(L("tools." + key).Replace("%{count}", count.ToString()))
            .FontSize(12).Color(Design.Muted));
        switch (Field(family, "type"))
        {
            case "read":
                string path = Field(family, "path");
                FileRow(path);
                FieldRow(Field(family, "note"));
                if (Field(data, "status") == "completed" && data["image_reads"] is not JsonArray { Count: > 0 })
                    rows.Add(ReadFileTool(path, Field(family, "first_line"), output));
                break;
            case "search":
                FieldRow(Field(family, "pattern"), copy: "tools.copy_pattern");
                FieldRow(Field(family, "glob"));
                FileRow(Field(family, "path"));
                if (family?["hits"] is JsonArray { Count: > 0 } hits)
                {
                    Caption("results", hits.Count);
                    rows.Add(ToolList(hits, hit =>
                    {
                        string file = Field(hit, "path"), number = Field(hit, "line");
                        string title = number.Length == 0 ? file : $"{file}:{number}";
                        var link = ToolLink(title, () => _ = OpenMessageLink(file));
                        string text = Field(hit, "text");
                        return text.Length == 0 ? link : Column(link,
                            Text(text).Font(CodeFont).FontSize(12).Wrap().Selectable()).Gap(2);
                    }));
                }
                break;
            case "fetch":
                BrowserLink(Field(family, "url"));
                FieldRow(Field(family, "prompt"), "tools.prompt", "tools.copy_prompt");
                break;
            case "web_search":
                FieldRow(Field(family, "query"), copy: "tools.copy_query");
                if (family?["links"] is JsonArray { Count: > 0 } links)
                {
                    Caption("links", links.Count);
                    foreach (var link in links) BrowserLink(Field(link, "url"), Field(link, "title"));
                }
                break;
            case "question":
                if (family?["questions"] is JsonArray questions)
                {
                    Caption("questions", questions.Count);
                    foreach (var question in questions.OfType<JsonObject>())
                    {
                        FieldRow(Field(question, "question"), copy: "chat.copy_text");
                        string[] answers = [.. Elements(question["answers"]).Select(answer => answer.ToString())];
                        foreach (var option in Elements(question["options"]))
                        {
                            string optionLabel = Field(option, "label");
                            string description = Field(option, "description");
                            rows.Add(Row(Design.Icon(answers.Contains(optionLabel) ? "circle-check" : "square", 14),
                                Text(description.Length > 0 ? optionLabel + " · " + description : optionLabel)
                                    .Wrap().Selectable().Grow()).Gap(6).AlignItems(Align.Center));
                        }
                        if (answers.Length != 0)
                            FieldRow(L("tools.answered").Replace("%{answer}", string.Join(", ", answers)));
                    }
                }
                break;
            case "load_tools":
                FieldRow(Field(family, "query"), copy: "tools.copy_query");
                FieldRow(string.Join("\n", Elements(family?["tools"])), "tools.loaded");
                break;
            case "skill": FieldRow(Field(family, "name")); break;
            case "review":
                FieldRow(Field(family, "action"));
                if (Field(family, "risk") is { Length: > 0 } risk)
                    FieldRow(L("tools.risk").Replace("%{level}", risk));
                break;
            case "image_generation": FieldRow(Field(family, "prompt"), "tools.prompt", "tools.copy_prompt"); break;
            case "wait": break;
            default:
                if (entry.Kind == "web_search") FieldRow(Field(data, "query"), copy: "tools.copy_query");
                else if (server is "node_repl" or "cua_repl" && tool == "js") Script(Field(input, "code"));
                else if (server == "tcode_visualize" && tool == "visualize")
                {
                    if (Field(input, "html") is { Length: > 0 } html)
                    {
                        AddCopy("chat.copy_html", html);
                        rows.Add(CodeFence(new HighlightedCode(html, "html"), html, this));
                    }
                    else FileRow(Field(input, "path"));
                }
                else if (server == "tcode_control" && DescribeThread(tool, input) != null)
                {
                    FieldRow(Subject(input, "text", "message"), "tools.message", "chat.copy_text");
                    var anchors = ToolThreads(input, Field(data, "output"));
                    if (anchors.Count > 0)
                    {
                        rows.Add(Text(L("tools.threads_caption")).FontSize(12).Color(Design.Muted));
                        foreach (var (anchor, name) in anchors)
                        {
                            bool current = anchor.Machine is null && anchor.Thread == SessionId;
                            string label = current ? L("tools.this_thread") : name ?? Field(ThreadMeta(anchor.Thread), "title");
                            if (label.Length == 0) label = anchor.Thread;
                            if (anchor.Position is long position) label += " #" + position;
                            if (anchor.Machine != null) label += " · " + anchor.Machine;
                            rows.Add(ToolLink(label, () => _ = OpenThreadAnchor(anchor, beside: !current))
                                .TestId("tool-open-" + anchor.Thread));
                            string target = anchor.Thread + (anchor.Machine is null ? "" : "@" + anchor.Machine);
                            AddCopy("tools.copy_link", "tcode-thread://" + target +
                                (anchor.Position == null ? "" : "#" + anchor.Position));
                        }
                    }
                }
                else if (server == "tcode_preview" && DescribePreview(tool, input) != null)
                {
                    Script(Field(input, "js"));
                    FieldRow(Subject(input, "selector", "ref"), copy: "tools.copy_selector");
                    var page = ToolResult(Field(data, "output"));
                    string url = Field(page, "url");
                    BrowserLink(url.Length > 0 ? url : Field(input, "url"), Field(page, "title"));
                    if (Flag(page, "timed_out")) FieldRow(L("tools.timed_out"));
                    if (Field(page, "outline") is { Length: > 0 } outline)
                        FieldRow(outline, "tools.page_elements");
                }
                else if (server == "tcode_computer_use" && DescribeDesktop(tool, input) != null)
                {
                    if (input?["actions"] is JsonArray { Count: > 0 } steps)
                    {
                        rows.Add(Text(L("tools.steps_caption")).FontSize(12).Color(Design.Muted));
                        rows.Add(ToolList(steps, step => Text(string.Join(" · ",
                            new[] { Field(step, "action"), Subject(step, "text", "ref", "button", "direction") }
                            .Where(part => part.Length > 0))).Wrap().Selectable()));
                    }
                    if (Field(data, "output") is { Length: > 0 } tree)
                    {
                        var summary = ToolResult(tree);
                        if (summary != null) FieldRow(Field(summary, "message"));
                        else rows.Add(ChatDisclosure(L("tools.ui_tree"),
                            () => ScrollView(Text(tree).Font(CodeFont).Selectable(), ScrollAxes.Both).MaxHeight(230)));
                    }
                }
                break;
        }
        return rows.Count == 0 ? null : Column([.. rows]).Gap(5).AlignItems(Align.Stretch).MinWidth(0);
    }

    private static Node ToolLink(string text, Action open) =>
        Text(text).Wrap().Color(Design.Blue).Focusable().Role(Fuju.Accessibility.SemanticRole.Button)
            .AccessibleName(text).Clickable(open);

    private Node ToolList(JsonArray data, Func<JsonNode, Node> view)
    {
        var limit = new Signal<int>(10);
        return Dynamic(() =>
        {
            var rows = Column(Elements(data).Take(limit.Value).Select(view).ToArray()).AlignItems(Align.Stretch).Gap(6);
            int remaining = data.Count - limit.Value;
            if (remaining > 0)
                rows.Add(SubtleButton(L("tools.more_results").Replace("%{count}", remaining.ToString()),
                    () => limit.Value += 50).AlignSelf(Align.Start));
            if (limit.Value > 10) rows.Add(SubtleButton(L("tools.show_less"), () => limit.Value = 10).AlignSelf(Align.Start));
            return rows;
        });
    }

    private static int LineCount(string text) =>
        text.Length == 0 ? 0 : text.AsSpan().Count('\n') + (text.EndsWith('\n') ? 0 : 1);

    private Node ReadFileTool(string path, string start, Func<string> output)
    {
        var expanded = new Signal<bool>(false);
        long? first = long.TryParse(start, out long line) && line is >= 0 and <= int.MaxValue ? line : null;
        return Dynamic(() =>
        {
            string text = output();
            int total = LineCount(text);
            if (total == 0) return Stack();
            int shown = Math.Min(expanded.Value ? 300 : 16, total);
            var lines = text.Split('\n', shown + 1);
            var source = string.Join('\n', lines.Take(shown));
            var code = new HighlightedCode(source, Path.GetExtension(path).TrimStart('.'));
            var view = Row().AlignItems(Align.Start).Gap(10);
            var result = Column().AlignItems(Align.Stretch).Gap(4);
            if (first is long offset)
            {
                result.Add(Text(L("tools.line_range").Replace("%{first}", first.ToString()).Replace("%{last}",
                    (offset + total - 1).ToString())).Color(Design.Muted).FontSize(12));
                view.Add(Text(string.Join('\n', Enumerable.Range(0, shown).Select(i => offset + i)))
                    .Font(CodeFont).FontSize(13).LineHeight(19).Color(Design.Muted));
            }
            view.Add(code.FontSize(13).LineHeight(19));
            result.Add(ScrollView(view, ScrollAxes.Both).MaxHeight(300));
            if (total > 16)
                result.Add(SubtleButton(expanded.Value ? L("tools.show_less") :
                    L("tools.more_lines").Replace("%{count}", (total - shown).ToString()),
                    () => expanded.Value = !expanded.Value).AlignSelf(Align.Start));
            if (expanded.Value && total > shown)
                result.Add(Text(L("tools.lines_not_shown").Replace("%{count}", (total - shown).ToString()))
                    .Color(Design.Muted).Wrap().FontSize(12));
            return result;
        });
    }

    private static JsonObject? ToolResult(string output)
    {
        if (output.Length is 0 or > 1_048_576 || !output.AsSpan().TrimStart().StartsWith("{")) return null;
        try { return JsonNode.Parse(output, documentOptions: new() { AllowDuplicateProperties = false }) as JsonObject; }
        catch (JsonException) { return null; }
    }

    internal static Dictionary<ThreadAnchor, string?> ToolThreads(JsonObject? input, string output)
    {
        var found = new Dictionary<ThreadAnchor, string?>();
        string? machine = Field(input, "machine") is { Length: > 0 } host ? host : null;
        void Visit(JsonNode? node, bool target = false, string? title = null)
        {
            if (found.Count >= 64) return;
            if (node is JsonObject obj)
            {
                var label = Field(obj, "title");
                foreach (var field in obj)
                    Visit(field.Value, field.Key is "thread_id" or "thread_ids" or "target" or "new_thread_id"
                        or "parent_session_id" or "parent" or "children" or "forked_from" or "started_by",
                        label.Length == 0 ? null : label);
            }
            else if (node is JsonArray list)
                foreach (var child in list) Visit(child, target, title);
            else if (node is JsonValue value && value.TryGetValue<string>(out string? text))
            {
                if (text.Length > 1_048_576) return;
                foreach (var word in text.Split([' ', '\n', '\r', '\t', '(', ')', '[', ']', ',', '"'], StringSplitOptions.RemoveEmptyEntries))
                {
                    if (found.Count >= 64) break;
                    var link = ThreadAnchor.Parse(word);
                    if (link == null && (target || word.Contains('#') && Guid.TryParse(word.Split('#')[0], out _)))
                        link = ThreadAnchor.Parse("tcode-thread://" + word);
                    if (link == null) continue;
                    var key = link.Machine == null ? link with { Machine = machine } : link;
                    if (title != null || !found.ContainsKey(key)) found[key] = title;
                }
            }
        }
        Visit(input);
        Visit(ToolResult(output) ?? (JsonNode?)JsonValue.Create(output));
        return found;
    }
}
