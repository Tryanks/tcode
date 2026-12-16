using System.Runtime.CompilerServices;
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
    private sealed record DiffMark(string Session, string Section, string File, bool Old, int Anchor, int Active)
    {
        public bool Covers(int line) => line >= Math.Min(Anchor, Active) && line <= Math.Max(Anchor, Active);
    }

    private readonly Signal<DiffMark?> diffMark = new(null);
    private readonly ConditionalWeakTable<Node, DiffMark> gutters = new();

    private string DiffSection(TurnPatch? turn) =>
        turn?.Scope.Source == DiffSource.Approval ? $"proposal:{turn.Scope.Session}:{turn.Scope.Id}" :
        turn != null ? $"turn:{turn.Number}" : BranchDiff ? "branch" : "unstaged";

    private void CopyDiff(string text)
    {
        if (window.Clipboard is { } clipboard) _ = clipboard.SetTextAsync(text);
    }

    private Node DiffGutter(Node number, DiffDocument file, TurnPatch? turn, bool old, int line)
    {
        var mark = new DiffMark(SessionId, DiffSection(turn), file.Path, old, line, line);
        gutters.Add(number, mark);
        bool Same(DiffMark other) => mark.Session == other.Session && mark.Section == other.Section &&
            mark.File == other.File && mark.Old == other.Old;
        bool Selected() => diffMark.Value is { } current && Same(current) && current.Covers(line);
        void Select(bool extend)
        {
            if (extend && diffMark.Peek() is { } origin && Same(origin) &&
                UnifiedDiff.Select(file.Lines, old, origin.Anchor, line) != null)
                diffMark.Value = origin with { Active = line };
            else diffMark.Value = mark;
        }
        void Drag(DragEventArgs e)
        {
            if (e.Phase == DragPhase.Cancelled || WindowHost is not { } host) return;
            var bounds = number.BoundsInWindow;
            var point = new Point(bounds.X + bounds.Width / 2, bounds.Y + e.Position.Y);
            for (Node? hit = host.HitTest(point); hit != null; hit = hit.Parent)
                if (gutters.TryGetValue(hit, out var target) && Same(target))
                {
                    if (diffMark.Peek() is { } source && Same(source) && source.Active != target.Active &&
                        UnifiedDiff.Select(file.Lines, old, source.Anchor, target.Active) != null)
                        diffMark.Value = source with { Active = target.Active };
                    return;
                }
        }
        return number.MinHeight(21).AlignSelf(Align.Stretch).Focusable().Role(SemanticRole.Button)
            .AccessibleName((old ? "−" : "+") + line)
            .TestId("diff-line-" + (old ? "old-" : "new-") + line + "-" + file.Path)
            .Background(() => Selected() ? window.Theme.Get(Design.Active) : Color.Transparent)
            .OnPointerPressed(e =>
            {
                if (e.Button != PointerButton.Primary) return;
                number.Focus();
                Select(e.Modifiers.HasFlag(KeyModifiers.Shift));
                e.Handled = true;
            })
            .Draggable(Drag, threshold: 2)
            .OnKeyDown(e =>
            {
                if (e.Key == Key.Enter || e.Key == Key.Space) Select(e.Modifiers.HasFlag(KeyModifiers.Shift));
                else if (e.Key == Key.Escape) diffMark.Value = null;
                else if (e.Key.CodePoint is 'c' or 'C' && (e.Modifiers & (KeyModifiers.Control | KeyModifiers.Meta)) != 0 &&
                    diffMark.Value is { } selection && Same(selection) &&
                    UnifiedDiff.Select(file.Lines, old, selection.Anchor, selection.Active) is { } slice) CopyDiff(slice.Source);
                else return;
                e.Handled = true;
            });
    }

    private Node DiffSelectionBar(List<PatchRow> rows, TurnPatch? turn) => Dynamic(() =>
    {
        if (diffMark.Value is not { } mark || mark.Session != SessionId || mark.Section != DiffSection(turn) ||
            rows.FirstOrDefault(r => r.Type == "file" && r.Document?.Path == mark.File)?.Document is not { } file ||
            UnifiedDiff.Select(file.Lines, mark.Old, mark.Anchor, mark.Active) is not { } selected) return Stack();
        string range = selected.Start == selected.End ? selected.Start.ToString() : $"{selected.Start}–{selected.End}";
        string label = Path.GetFileName(mark.File.Replace('\\', '/')) + ":" + (mark.Old ? "−" : "+") + range;
        float size = Design.Compact ? 44 : 28;
        var bar = Row(Text(label).Font(Design.Mono).FontSize(12).MaxLines(1).Grow().MinWidth(0),
            Design.IconButton("copy", L("diff.copy_selected_lines"), () => CopyDiff(selected.Source), 14, size)
                .TestId("diff-copy-selected")).AlignItems(Align.Center).Padding(8, 0).Gap(6).Background(Design.Secondary);
        if (!ViewOnly && turn?.Scope.Source != DiffSource.Approval) bar.Add(SubtleButton(L("diff.add_comment"), () => StartDiffComment(file, turn, selected))
            .TestId("diff-add-selected"));
        bar.Add(Design.IconButton("close", L("controls.close"), () => diffMark.Value = null, 14, size));
        return bar;
    });

    private MenuEntry[] DiffFileMenu(PatchRow row)
    {
        string path = DiffPath(row.Document!.Path) ?? row.Document.Path;
        var items = new List<MenuEntry>();
        void Add(string key, Action open) => items.Add(MenuFlyoutItem(L(key), WindowMenuAnchor.Action(window, open)));
        Add("chat.open", () => _ = OpenMessageLink(path));
        if (CanOpenEditor) Add(IsLocalHost ? "chat.open_zed" : "chat.open_zed_remote", () => _ = OpenEditor(path));
        if (IsLocalHost && Path.GetDirectoryName(path) is { Length: > 0 } folder)
            Add("chat.reveal_in_file_manager", () => RevealProject(folder));
        items.Add(MenuFlyoutSeparator());
        Add("chat.copy_path", () => CopyDiff(path));
        if (row.FileName != path) Add("markdown.path_copy_relative", () => CopyDiff(row.FileName));
        return [.. items];
    }

    private MenuEntry[] DiffLineMenu(DiffDocument file, UnifiedDiff.Line line, TurnPatch? turn, bool old)
    {
        int number = (old ? line.Old : line.New)!.Value;
        UnifiedDiff.Selection? Selected()
        {
            if (diffMark.Value is not { } mark || mark.Session != SessionId || mark.Section != DiffSection(turn) ||
                mark.File != file.Path || mark.Old != old || !mark.Covers(number)) return null;
            return UnifiedDiff.Select(file.Lines, old, mark.Anchor, mark.Active);
        }
        var items = new List<MenuEntry>
        {
            MenuFlyoutItem(L("diff.copy_line"), () => CopyDiff(line.Source(old))),
            MenuFlyoutItem(L("diff.copy_selected_lines"), () =>
            {
                if (Selected() is { } selected) CopyDiff(selected.Source);
            }, isEnabled: () => Selected() != null)
        };
        if (!ViewOnly && turn?.Scope.Source != DiffSource.Approval) items.Add(MenuFlyoutItem(L("diff.add_comment"), WindowMenuAnchor.Action(window, () =>
        {
            if ((Selected() ?? UnifiedDiff.Select(file.Lines, old, number, number)) is { } chosen)
                StartDiffComment(file, turn, chosen);
        })));
        return [.. items];
    }

    private void StartDiffComment(DiffDocument file, TurnPatch? turn, UnifiedDiff.Selection selection)
    {
        if (ViewOnly || turn?.Scope.Source == DiffSource.Approval || conversationScope is not { IsDisposed: false } lifetime) return;
        lifetime.Run(() => { _ = CommentOnDiff(file, turn, selection); });
    }

    private async Task CommentOnDiff(DiffDocument file, TurnPatch? turn, UnifiedDiff.Selection selection)
    {
        string session = SessionId, section = DiffSection(turn);
        var generation = diffRequest;
        var old = new Signal<bool>(selection.Old);
        var range = TextField(selection.Start == selection.End ? selection.Start.ToString() : $"{selection.Start}–{selection.End}")
            .Header(file.Path).Placeholder("12–14").TestId("diff-comment-range");
        var body = TextArea().Header(L("diff.comment_placeholder")).Height(100).TestId("diff-comment-body");
        var error = new Signal<string>("");
        UnifiedDiff.Selection? selected = null;
        var submitted = await SettingsDialog(L("diff.add_comment"), done => Column(
            CheckBox(L("pull_requests.conversation.base_side"), () => old.Value, v => old.Value = v),
            range, body, Show(() => error.Value.Length > 0, () => Text(() => error.Value).Color(Design.Negative).Wrap()),
            Row(SubtleButton(L("settings.cancel"), () => done(false)), AccentButton(L("diff.submit_comment"), () =>
            {
                var fields = range.Text.Replace('–', '-').Split('-', 2, StringSplitOptions.TrimEntries);
                if (!int.TryParse(fields[0], out int start) || !int.TryParse(fields[^1], out int end) ||
                    (selected = UnifiedDiff.Select(file.Lines, old.Value, start, end)) == null)
                    error.Value = L("diff.no_text");
                else if (string.IsNullOrWhiteSpace(body.Text)) body.Focus();
                else done(true);
            }).TestId("diff-comment-submit")).Gap(6).Justify(Justify.End)).Gap(8).AlignItems(Align.Stretch));
        if (!submitted || selected == null || ViewOnly || session != SessionId || generation != diffRequest) return;
        string title = turn == null ? BranchDiff ? "Branch changes" : "Working tree" : $"Turn {turn.Number}";
        var response = await SendCommand("add_review_comment", new()
        {
            ["session_id"] = session, ["comment"] = new JsonObject
            {
                ["file"] = file.Path, ["line_start"] = selected.Start, ["line_end"] = selected.End,
                ["side"] = selected.Old ? "old" : "new", ["text"] = body.Text.Trim(), ["code_excerpt"] = selected.Excerpt,
                ["section_id"] = section, ["section_title"] = title,
                ["start_index"] = selected.First, ["end_index"] = selected.Last
            }
        });
        if (response != null && session == SessionId && generation == diffRequest) diffMark.Value = null;
    }
}
