using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Input;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    internal static string FileMention(string path)
    {
        var label = MarkdownLabel(path[(path.LastIndexOfAny(['/', '\\']) + 1)..]);
        var url = new StringBuilder();
        foreach (byte octet in Encoding.UTF8.GetBytes(path))
        {
            var c = (char)octet;
            if (char.IsAsciiLetterOrDigit(c) || "-_.!~*';,/:@&=+$".Contains(c)) url.Append(c);
            else url.Append('%').Append(octet.ToString("X2"));
        }
        return $"[{label}]({url})";
    }

    private static string MarkdownLabel(string label) => label.Replace("\\", "\\\\").Replace("[", "\\[").Replace("]", "\\]");

    private sealed record Suggestion(string Label, string Detail, string Insert, bool Model = false);
    private sealed record ComposerTrigger(char Kind, string Query, int Start, int End);

    private sealed class ComposerSuggestions(Workspace owner, string host, string id, MessageDraft draft) : Component
    {
        internal TextEditorNode Editor = null!;
        private readonly Signal<ComposerTrigger?> trigger = new(null);
        private readonly Signal<int> selection = new(0);
        private readonly Signal<JsonNode[]> paths = new([]);
        private string? listedCwd;
        private bool listing;

        protected override Node Build() => Dynamic(() =>
        {
            _ = owner.ConversationControlsRevision;
            if (trigger.Value is not { } range) return Column();
            var list = Choices(range).ToArray();
            var rows = Column().Gap(2).AlignItems(Align.Stretch);
            for (int index = 0; index < list.Length; index++)
            {
                var choice = list[index];
                int row = index;
                rows.Add(ToggleButton(choice.Label, () => selection.Value == row,
                    _ => Accept(range, choice)).AccessibleDescription(choice.Detail));
            }
            return ScrollView(rows).MaxHeight(125).AccessibleName(owner.L("composer.trigger_results"));
        });

        internal void Edited(string text)
        {
            // The editor publishes its new cursor at the end of the input operation.
            owner.window.Post(() => { if (IsMounted && draft.Text.Value == text) Detect(text); });
        }

        private void Detect(string text)
        {
            var caret = Math.Clamp(Editor.Selection.Caret, 0, text.Length);
            var prefix = text[..caret];
            ComposerTrigger? next = null;
            if (prefix.StartsWith("/model ", StringComparison.OrdinalIgnoreCase))
                next = new('m', prefix[7..].Trim(), 0, caret);
            else if (prefix.StartsWith('/') && !prefix[1..].Any(c => char.IsWhiteSpace(c) || c == '/'))
                next = new('/', prefix[1..], 0, caret);
            else
            {
                int start = caret;
                while (start > 0 && !char.IsWhiteSpace(text[start - 1])) start--;
                if (start < caret && text[start] is '@' or '$') next = new(text[start], text[(start + 1)..caret], start, caret);
            }
            if (trigger.Value != next) selection.Value = 0;
            trigger.Value = next;
            if (next?.Kind == '@') EnsurePaths();
        }

        internal void ShowAll()
        {
            if (trigger.Value?.Kind == '*') { trigger.Value = null; return; }
            var (anchor, caret) = Editor.Selection;
            trigger.Value = new('*', "", Math.Min(anchor, caret), Math.Max(anchor, caret));
            selection.Value = 0;
            EnsurePaths();
        }

        private void EnsurePaths()
        {
            string cwd = Field(owner.SessionStatus, "cwd");
            if (listing || listedCwd == cwd) return;
            listing = true;
            _ = Load(cwd);
        }

        private async Task Load(string cwd)
        {
            var response = await owner.Query("list_active_workspace", new() { ["session_id"] = id }).ConfigureAwait(false);
            owner.window.Post(() =>
            {
                if (!IsMounted || owner.HostId != host || owner.SessionId != id) return;
                listing = false;
                if (Field(response, "type") != "active_workspace") return;
                listedCwd = cwd;
                paths.Value = Elements(response?["content"]?["entries"]).ToArray();
            });
        }

        private IEnumerable<Suggestion> Choices(ComposerTrigger range)
        {
            IEnumerable<Suggestion> Matching(IEnumerable<Suggestion> source) =>
                source.Where(s => s.Label.Contains(range.Query, StringComparison.OrdinalIgnoreCase) ||
                    s.Detail.Contains(range.Query, StringComparison.OrdinalIgnoreCase));
            if (range.Kind == 'm')
            {
                yield return new(owner.L("composer.search_models") + " · " + range.Query, "", "", true);
                yield break;
            }
            if (range.Kind is '*' or '/' or '$')
            {
                var rows = new List<Suggestion>();
                if (range.Kind != '$')
                {
                    rows.Add(new("/model", owner.L("composer.cmd_model_desc"), "", true));
                    rows.Add(new("/later", owner.L("composer.cmd_later_desc"), "/later"));
                    if (owner.SessionStatus?["goal_control"] is not null)
                        rows.Add(new("/goal", owner.L("composer.cmd_goal_desc").Replace("%{provider}", ProviderTitle(Field(owner.SessionStatus, "provider"))), "/goal"));
                    if (Flag(owner.SessionStatus, "manual_compaction")) rows.Add(new("/compact", owner.L("composer.cmd_compact_desc"), "/compact"));
                }
                foreach (var command in Elements(owner.SessionStatus?["provider_commands"]))
                {
                    var kind = Field(command, "kind") == "skill" ? '$' : '/';
                    if (range.Kind != '*' && range.Kind != kind) continue;
                    var label = kind + Field(command, "name").TrimStart('/', '$');
                    rows.Add(new(label, Field(command, "description"), label));
                }
                foreach (var match in Matching(rows).DistinctBy(row => row.Label).Take(12)) yield return match;
            }
            if (range.Kind is '*' or '@')
            {
                if (range.Query.Length > 0 && Flag(owner.SessionStatus?["control"], "tools_offered"))
                {
                    var threads = owner.Common.Sessions.Values.Where(s => Field(s, "id") != id && s["draft_text"] == null)
                        .Select(s => new Suggestion("@" + Field(s, "title"), owner.L("sidebar.threads"),
                            "[@" + MarkdownLabel(Field(s, "title")) + "](tcode-thread://" + Field(s, "id") + ")"));
                    foreach (var match in Matching(threads).Take(5)) yield return match;
                }
                var files = paths.Value.Select(file => new Suggestion(Field(file, "rel_path"), "", ""));
                foreach (var match in Matching(files).Take(12)) yield return match with { Insert = FileMention(match.Label) };
            }
        }

        private void Accept(ComposerTrigger range, Suggestion choice)
        {
            if (owner.HostId != host || owner.SessionId != id || owner.ViewOnly) return;
            string previous = draft.Text.Value;
            if (range.Start > previous.Length || range.End > previous.Length) return;
            var text = choice.Model ? "" : choice.Insert + " ";
            owner.UpdateMessageText(id, draft, previous[..range.Start] + text + previous[range.End..]);
            trigger.Value = null;
            int caret = range.Start + text.Length;
            owner.window.Post(() => { if (Editor.IsMounted) Editor.Select(caret, caret); });
            if (choice.Model) _ = owner.ChooseConversationModel(range.Kind == 'm' ? range.Query : "");
        }

        internal bool Handle(KeyEventArgs e)
        {
            if (trigger.Value is not { } range || e.Modifiers != KeyModifiers.None) return false;
            if (e.Key == Key.Escape) trigger.Value = null;
            else
            {
                var choices = Choices(range).ToArray();
                if (choices.Length == 0) return false;
                int index = Math.Clamp(selection.Value, 0, choices.Length - 1);
                if (e.Key == NamedKey.ArrowDown) selection.Value = (index + 1) % choices.Length;
                else if (e.Key == NamedKey.ArrowUp) selection.Value = (index + choices.Length - 1) % choices.Length;
                else if (e.Key == Key.Enter || e.Key == NamedKey.Tab) Accept(range, choices[index]);
                else return false;
            }
            e.Handled = true;
            return true;
        }
    }
}
