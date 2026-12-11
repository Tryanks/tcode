using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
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

    private sealed record Suggestion(string Label, string Detail, string Insert, bool Model = false, string Icon = "box", string Group = "");
    private sealed record ComposerTrigger(char Kind, string Query, int Start, int End);

    private sealed class ComposerSuggestions(Workspace owner, string host, string id, MessageDraft draft) : Component
    {
        internal TextEditorNode Editor = null!;
        private readonly Signal<ComposerTrigger?> trigger = new(null);
        private readonly Signal<int> selection = new(0);
        private readonly Signal<JsonNode[]> paths = new([]);
        private string? requestedCwd;
        private Node[] visibleRows = [];
        private readonly Signal<bool> listing = new(false);
        private readonly Signal<string> listingError = new(""), listingNote = new("");

        protected override Node Build() => Dynamic(() =>
        {
            _ = owner.ConversationControlsRevision;
            if (trigger.Value is not { } range) return Column();
            var list = Choices(range).ToArray();
            if (list.Length == 0 && range.Kind != '@') return Column();
            visibleRows = new Node[list.Length];
            var rows = Column().AlignItems(Align.Stretch).Padding(4);
            string group = "";
            foreach (var (choice, index) in list.Select((item, i) => (item, i)))
            {
                if (choice.Group.Length != 0 && choice.Group != group)
                {
                    group = choice.Group;
                    rows.Add(Text(group).FontSize(12).LineHeight(16).Color(Design.Muted).Padding(8, 4));
                }
                var row = Row(Design.Icon(choice.Icon, 16),
                    Text(choice.Label).FontSize(Design.Compact ? 16 : 14).LineHeight(20).MaxLines(1).Color(Design.Ink))
                    .AlignItems(Align.Center).Gap(8).Padding(8, 4).CornerRadius(8).MinHeight(Design.Compact ? 44 : 28)
                    .Role(SemanticRole.ListBoxOption).AccessibleName((choice.Label + " " + choice.Detail).Trim())
                    .Background(() => selection.Value == index ? owner.window.Theme.Get(Design.Active) : Color.Transparent)
                    .OnPointerMoved(_ => selection.Value = index).Clickable(() => Accept(range, choice));
                if (choice.Detail.Length != 0)
                    row.Add(Text(choice.Detail).FontSize(Design.Compact ? 16 : 14).LineHeight(20).MaxLines(1).Color(Design.Muted).Grow());
                visibleRows[index] = row;
                rows.Add(row);
            }
            if (list.Length == 0)
            {
                string empty = listingError.Value.Length != 0 ? owner.L("composer.files_failed").Replace("%{reason}", listingError.Value)
                    : owner.L(listing.Value ? "composer.searching" : "composer.no_files");
                rows.Add(Text(empty).FontSize(14).LineHeight(20).Color(Design.Muted).Padding(8, 4).Wrap());
            }
            var panel = Column(ScrollView(rows).MaxHeight(286)).AlignItems(Align.Stretch)
                .Border(1, Design.Border).CornerRadius(12).Background(Design.Popover).Elevation(Design.OverlayShadow).Clip()
                .Role(SemanticRole.ListBox).AccessibleName(owner.L("composer.trigger_results")).TestId("composer-suggestions");
            if (range.Kind == '@' && listingNote.Value.Length != 0)
                panel.Add(Text(listingNote.Value).FontSize(12).LineHeight(16).Color(Design.Muted).Padding(12, 0, 12, 6).Wrap());
            return Column(panel).AlignItems(Align.Stretch).Padding(0, 0, 0, 8);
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
            if (requestedCwd == cwd) return;
            requestedCwd = cwd;
            listing.Value = true;
            listingError.Value = listingNote.Value = "";
            paths.Value = [];
            _ = Load(cwd);
        }

        private async Task Load(string cwd)
        {
            var response = await owner.Query("list_active_workspace", new() { ["session_id"] = id }).ConfigureAwait(false);
            owner.window.Post(() =>
            {
                if (!IsMounted || owner.HostId != host || owner.SessionId != id || requestedCwd != cwd) return;
                listing.Value = false;
                if (Field(response, "type") != "active_workspace")
                {
                    listingError.Value = owner.Error;
                    return;
                }
                var content = response?["content"];
                paths.Value = Elements(content?["entries"]).ToArray();
                var notes = new List<string>();
                if (Flag(content, "truncated"))
                    notes.Add(owner.L("composer.files_truncated").Replace("%{count}", paths.Value.Length.ToString()));
                var unreadable = Elements(content?["unreadable"]).ToArray();
                if (unreadable.Length != 0)
                    notes.Add(owner.L("composer.files_unreadable").Replace("%{count}", unreadable.Length.ToString())
                        .Replace("%{reason}", unreadable[0].ToString()));
                listingNote.Value = string.Join("\n", notes);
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
                string builtin = owner.L("composer.group_builtin");
                var rows = new List<Suggestion>();
                if (range.Kind != '$')
                {
                    rows.Add(new("/model", owner.L("composer.cmd_model_desc"), "", true, Group: builtin));
                    rows.Add(new("/later", owner.L("composer.cmd_later_desc"), "/later", Group: builtin));
                    if (owner.SessionStatus?["goal_control"] is not null)
                        rows.Add(new("/goal", owner.L("composer.cmd_goal_desc").Replace("%{provider}", ProviderTitle(Field(owner.SessionStatus, "provider"))), "/goal", Group: builtin));
                    if (Flag(owner.SessionStatus, "manual_compaction")) rows.Add(new("/compact", owner.L("composer.cmd_compact_desc"), "/compact", Group: builtin));
                }
                foreach (var command in Elements(owner.SessionStatus?["provider_commands"]))
                {
                    var kind = Field(command, "kind") == "skill" ? '$' : '/';
                    if (range.Kind != '*' && range.Kind != kind) continue;
                    var label = kind + Field(command, "name").TrimStart('/', '$');
                    rows.Add(new(label, Field(command, "description"), label, Icon: kind == '$' ? "ruler" : "box",
                        Group: kind == '$' ? owner.L("composer.group_skills") : ProviderTitle(Field(owner.SessionStatus, "provider"))));
                }
                foreach (var match in Matching(rows).DistinctBy(row => row.Label).Take(12)) yield return match;
            }
            if (range.Kind is '*' or '@')
            {
                var threadMatches = range.Query.Length != 0 && Flag(owner.SessionStatus?["control"], "tools_offered")
                    ? Matching(owner.Common.Sessions.Values.Where(s => Field(s, "id") != id && s["draft_text"] == null)
                        .Select(s => new Suggestion("@" + Field(s, "title"), Field(owner.Common.Projects.GetValueOrDefault(Field(s, "project_id")), "name"),
                            "[@" + MarkdownLabel(Field(s, "title")) + "](tcode-thread://" + Field(s, "id") + ")", Icon: "message-square")))
                        .Take(5).ToArray() : [];
                foreach (var thread in threadMatches) yield return thread;
                var entries = paths.Value.AsEnumerable();
                if (range.Query.Length > 0)
                {
                    var match = StringComparison.OrdinalIgnoreCase;
                    entries = entries.Where(file => Field(file, "rel_path").Contains(range.Query, match))
                        .OrderBy(file => Field(file, "basename").StartsWith(range.Query, match) ? 0 :
                            Field(file, "basename").Contains(range.Query, match) ? 1 : 2)
                        .ThenBy(file => Encoding.UTF8.GetByteCount(Field(file, "rel_path")))
                        .ThenBy(file => Field(file, "rel_path"), StringComparer.Ordinal);
                }
                foreach (var file in entries.Take(50))
                    yield return new Suggestion(Field(file, "basename"), Field(file, "parent"), FileMention(Field(file, "rel_path")),
                        Icon: Flag(file, "is_dir") ? "folder-closed" : "file", Group: threadMatches.Length != 0 ? owner.L("composer.group_files") : "");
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
                if (e.Key == NamedKey.ArrowDown || e.Key == NamedKey.ArrowUp)
                {
                    int selected = selection.Value;
                    if (selected < visibleRows.Length && visibleRows[selected].IsMounted)
                        Scroller.BringIntoView(visibleRows[selected]);
                }
            }
            e.Handled = true;
            return true;
        }
    }
}
