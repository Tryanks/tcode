using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Input;
using Fuju.Platform;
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
            if (char.IsAsciiLetterOrDigit(c) || "-_.!~*';,/:@=+$".Contains(c)) url.Append(c);
            else url.Append('%').Append(octet.ToString("X2"));
        }
        return $"[{label}]({url})";
    }

    private static string MarkdownLabel(string label)
    {
        var result = new StringBuilder(label.Length);
        foreach (char c in label)
        {
            if ("\\[]*_~$<&^=+`".Contains(c)) result.Append('\\');
            result.Append(c);
        }
        return result.ToString();
    }

    private sealed record Suggestion(string Label, string Detail, string Insert, bool Model = false, string Icon = "box", string Group = "");
    internal sealed record ComposerTrigger(char Kind, string Query, int Start, int End)
    {
        internal static ComposerTrigger? At(string text, int caret)
        {
            if (caret <= 0 || caret > text.Length) return null;
            var prefix = text.AsSpan(0, caret);
            if (prefix[0] == '/')
            {
                if (prefix.Equals("/model", StringComparison.OrdinalIgnoreCase) ||
                    prefix.StartsWith("/model", StringComparison.Ordinal) && prefix.Length > 6 && char.IsWhiteSpace(prefix[6]))
                    return new('m', prefix[6..].Trim().ToString(), 0, caret);
                if (prefix.IndexOfAny(" \t\r\n") < 0)
                    return prefix[1..].Contains('/') ? null : new('/', prefix[1..].ToString(), 0, caret);
            }
            int start = caret;
            while (start > 0 && !char.IsWhiteSpace(text[start - 1])) start--;
            return start < caret && text[start] is '@' or '$' ? new(text[start], text[(start + 1)..caret], start, caret) : null;
        }
    }

    private sealed class ComposerSuggestions(Workspace owner, string host, string id, MessageDraft draft) : Component
    {
        internal TextEditorNode Editor = null!;
        private readonly Signal<ComposerTrigger?> trigger = new(null);
        private readonly Signal<int> selection = new(0);
        private readonly Signal<JsonNode[]> paths = new([]);
        private string? requestedCwd;
        private int fileRequest;
        private readonly Signal<JsonNode[]> settled = new([]);
        private int threadRequest;
        private string? threadQuery;
        private readonly Signal<string> threadError = new("");
        private readonly Signal<int> version = new(0);
        private Node[] visibleRows = [];
        private readonly Signal<bool> listing = new(false);
        private readonly Signal<string> listingError = new(""), listingNote = new("");

        protected override Node Build() => Dynamic(() =>
        {
            _ = owner.ConversationControlsRevision;
            if (trigger.Value is not { } range || draft.TextVersion != version.Value || !owner.ComposerEditable || owner.BlockingQuestion != null) return Column();
            _ = draft.Text.Value;
            if (range is { Kind: '@', Query.Length: > 0 } && ReadsThreads && threadQuery != range.Query)
                owner.window.Post(() => { if (IsMounted && trigger.Value == range) EnsureThreads(range); });
            if (range.Kind is '@' or '*' && requestedCwd != Field(owner.SessionStatus, "cwd"))
                owner.window.Post(() => { if (IsMounted && trigger.Value == range) EnsurePaths(); });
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
                    .TestId("composer-choice-" + index)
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
            if (range.Kind == '@' && threadError.Value.Length > 0)
                panel.Add(Text(threadError.Value).FontSize(12).LineHeight(16).Color(Design.Muted).Padding(12, 0, 12, 6).Wrap());
            if (range.Kind is '@' or '*' && listingNote.Value.Length != 0)
                panel.Add(Text(listingNote.Value).FontSize(12).LineHeight(16).Color(Design.Muted).Padding(12, 0, 12, 6).Wrap());
            return Column(panel).AlignItems(Align.Stretch).Padding(0, 0, 0, 8);
        });

        internal void Edited(string text)
        {
            // The editor publishes its new cursor at the end of the input operation.
            owner.window.Post(() => { if (IsMounted && draft.Text.Value == text) Detect(text); });
        }

        internal void Moved()
        {
            if (IsMounted && !Editor.IsComposing && Editor.IsFocused && trigger.Value?.Kind != '*')
                Detect(draft.Text.Value);
        }

        private void Detect(string text)
        {
            var (anchor, caret) = Editor.Selection;
            var next = !Editor.IsComposing && anchor == caret ? ComposerTrigger.At(text, caret) : null;
            if (next == trigger.Value && draft.TextVersion == version.Value) return;
            bool changed = next != trigger.Value;
            version.Value = draft.TextVersion;
            if (changed) selection.Value = 0;
            trigger.Value = next;
            if (next?.Kind == '@') EnsurePaths();
            if (!changed) return;
            ++threadRequest;
            settled.Value = [];
            threadError.Value = "";
            threadQuery = null;
        }

        private bool ReadsThreads => Flag(owner.SessionStatus?["control"], "tools_offered");

        private void EnsureThreads(ComposerTrigger range)
        {
            if (!ReadsThreads || threadQuery == range.Query) return;
            threadQuery = range.Query;
            _ = LoadThreads(range, ++threadRequest);
        }

        private async Task LoadThreads(ComposerTrigger range, int request)
        {
            string? error = null;
            var result = await owner.Request("query", "find_settled_sessions",
                new JsonObject { ["query"] = range.Query, ["limit"] = 100 }, onError: message => error = message).ConfigureAwait(false);
            owner.window.Post(() =>
            {
                if (!IsMounted || owner.HostId != host || owner.SessionId != id || request != threadRequest ||
                    range != trigger.Value || !ReadsThreads) return;
                threadError.Value = error ?? "";
                settled.Value = Elements(result?["content"]?["sessions"]).ToArray();
            });
        }

        internal void ShowAll()
        {
            if (trigger.Value?.Kind == '*') { trigger.Value = null; return; }
            var (anchor, caret) = Editor.Selection;
            version.Value = draft.TextVersion;
            trigger.Value = new('*', "", Math.Min(anchor, caret), Math.Max(anchor, caret));
            selection.Value = 0;
            EnsurePaths();
        }

        private void EnsurePaths()
        {
            string cwd = Field(owner.SessionStatus, "cwd");
            if (cwd.Length == 0 || requestedCwd == cwd && listingError.Value.Length == 0) return;
            requestedCwd = cwd;
            listing.Value = true;
            listingError.Value = listingNote.Value = "";
            paths.Value = [];
            _ = Load(cwd, ++fileRequest);
        }

        private async Task Load(string cwd, int request)
        {
            string? error = null;
            var response = await owner.Request("query", "list_active_workspace", SessionFields(id),
                onError: message => error = message).ConfigureAwait(false);
            owner.window.Post(() =>
            {
                if (!IsMounted || owner.HostId != host || owner.SessionId != id || request != fileRequest || requestedCwd != cwd) return;
                listing.Value = false;
                if (Field(response, "type") != "active_workspace")
                {
                    listingError.Value = error ?? owner.L("remote.state.reconnecting");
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
            if (range.Kind == 'm')
            {
                yield return new(range.Query.Length > 0 ? owner.L("composer.search_models") + " · " + range.Query : "/model",
                    owner.L("composer.cmd_model_desc"), "", true, Group: owner.L("composer.group_builtin"));
                yield break;
            }
            if (range.Kind is '*' or '/' or '$')
            {
                string builtin = owner.L("composer.group_builtin");
                string provider = owner.HarnessName(owner.SessionStatus);
                bool compact = owner.CompactOffered, goal = owner.GoalControl != null, btw = owner.SideQuestionsOffered;
                if (range.Kind != '$')
                {
                    bool Match(string command) => PaletteScore(range.Query, command) != null;
                    if (Match("model")) yield return new("/model", owner.L("composer.cmd_model_desc"), "", true, Group: builtin);
                    if (Match("later")) yield return new("/later", owner.L("composer.cmd_later_desc"), "/later", Group: builtin);
                    if (compact && Match("compact"))
                        yield return new("/compact", owner.L("composer.cmd_compact_desc"), "/compact", Group: builtin);
                    if (btw && Match("btw"))
                        yield return new("/btw", owner.L("composer.cmd_btw_desc").Replace("%{provider}", provider), "/btw", Group: builtin);
                    if (goal && Match("goal"))
                        yield return new("/goal", owner.L("composer.cmd_goal_desc").Replace("%{provider}", provider), "/goal", Group: builtin);
                }
                var matches = Elements(owner.SessionStatus?["provider_commands"])
                    .Select(c => (Kind: Field(c, "kind") == "skill" ? '$' : '/', Name: Field(c, "name"), Description: Field(c, "description")))
                    .Where(c => c.Name.Length != 0 && (range.Kind == '*' || range.Kind == c.Kind))
                    .Where(c => c.Kind != '/' || !(compact && c.Name == "compact" || goal && c.Name == "goal" || btw && c.Name == "btw"))
                    .Select(c => (Command: c, Score: PaletteScore(range.Query, c.Name)))
                    .Where(match => match.Score != null).OrderBy(match => match.Command.Kind == '$').ThenByDescending(match => match.Score);
                foreach (var (command, _) in matches)
                {
                    var label = command.Kind + command.Name;
                    bool skill = command.Kind == '$';
                    yield return new(label, command.Description, label, Icon: skill ? "ruler" : "box",
                        Group: skill ? owner.L("composer.group_skills") : owner.L("composer.group_provider").Replace("%{provider}", provider));
                }
            }
            if (range.Kind is '*' or '@')
            {
                _ = owner.IndexRevision;
                var threadMatches = range.Query.Length != 0 && ReadsThreads
                    ? owner.Common.Sessions.Values.Concat(settled.Value)
                        .DistinctBy(s => Field(s, "id")).Where(s => Field(s, "id") != id && s["draft_text"] == null)
                        .Select(s => (Session: s, Score: PaletteScore(range.Query, Field(s, "title"))))
                        .Where(m => m.Score != null).OrderByDescending(m => m.Score).Take(5)
                        .Select(m => m.Session).ToArray() : [];
                foreach (var thread in threadMatches)
                {
                    string title = Field(thread, "title");
                    yield return new(title, Field(owner.Common.Projects.GetValueOrDefault(Field(thread, "project_id")), "name"),
                        "[@" + MarkdownLabel(title) + "](tcode-thread://" + Field(thread, "id") + ")",
                        Icon: "message-square", Group: owner.L("control.reference.group"));
                }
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
            if (!IsMounted || !Editor.IsMounted || owner.HostId != host || owner.SessionId != id || !owner.ComposerEditable ||
                owner.BlockingQuestion != null || Editor.IsComposing ||
                trigger.Value != range || draft.TextVersion != version.Value) return;
            var previous = draft.Text.Value;
            if (range.End > previous.Length || Editor.Text != previous) return;
            string text = choice.Model ? "" : choice.Insert + " ";
            trigger.Value = null;
            ((ITextInputTarget)Editor).ReplaceText(range.Start, range.End - range.Start, text);
            if (draft.Text.Value == previous) owner.UpdateMessageText(id, draft, previous[..range.Start] + text + previous[range.End..]);
            int caret = range.Start + text.Length;
            if (!choice.Model) owner.window.Post(() =>
            {
                if (!Editor.IsMounted || owner.SessionId != id || owner.HostId != host) return;
                Editor.Focus();
                Editor.Select(caret, caret);
            });
            if (choice.Model) _ = owner.ChooseConversationModel(range.Kind == 'm' ? range.Query : "");
        }

        internal bool Handle(KeyEventArgs e)
        {
            if (trigger.Value is not { } range || (e.Modifiers & ~(KeyModifiers.CapsLock | KeyModifiers.NumLock)) != KeyModifiers.None ||
                draft.TextVersion != version.Value || !owner.ComposerEditable) return false;
            if (e.Key == Key.Escape) trigger.Value = null;
            else
            {
                if (e.Key != NamedKey.ArrowDown && e.Key != NamedKey.ArrowUp && e.Key != Key.Enter && e.Key != NamedKey.Tab) return false;
                var choices = Choices(range).ToArray();
                if (choices.Length == 0) return false;
                int index = Math.Clamp(selection.Value, 0, choices.Length - 1);
                if (e.Key == NamedKey.ArrowDown) selection.Value = (index + 1) % choices.Length;
                else if (e.Key == NamedKey.ArrowUp) selection.Value = (index + choices.Length - 1) % choices.Length;
                else if (e.Key == Key.Enter || e.Key == NamedKey.Tab) Accept(range, choices[index]);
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
