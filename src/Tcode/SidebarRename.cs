using Fuju;
using Fuju.Fluent;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed class SidebarRename(string id, string title)
    {
        internal string Id { get; } = id;
        internal string Value { get; set; } = title;
        internal bool SelectInitialTitle { get; set; } = true;
        internal TextEditorNode? Editor { get; set; }
    }

    [State] private partial SidebarRename? RenamingThread { get; set; }

    private void BeginSidebarRename(string id, string title)
    {
        if (!ViewOnly)
            RenamingThread = new SidebarRename(id, title);
    }

    private TextEditorNode SidebarRenameInput(SidebarRename editing)
    {
        var field = TextField(() => editing.Value, value => editing.Value = value)
            .AccessibleName(L("sidebar.ctx_rename")).TestId("thread-rename-input").ClearButton(false)
            .Height(32).MinWidth(0).Padding(10, 0).FontSize(14).LineHeight(20).Foreground(Design.Ink)
            .Background(Design.Canvas).Border(1, Design.Input).CornerRadius(10)
            .Focused(s => s.Border(1, window.Theme.Get(Design.Ink).WithAlpha(.22f)).Background(Design.Canvas));
        var selection = editing.Editor?.Selection;
        editing.Editor = field;
        field.OnKeyDown(e =>
        {
            if (RenamingThread != editing || e.Key != Key.Escape && e.Key != Key.Enter) return;
            e.Handled = true;
            string value = field.Text;
            RenamingThread = null;
            if (e.Key == Key.Enter && !ViewOnly)
                Command("rename_session", new() { ["session_id"] = editing.Id, ["title"] = value });
        });
        field.OnFocusChanged(focused =>
        {
            if (focused || !ReferenceEquals(editing.Editor, field) || RenamingThread != editing) return;
            window.Post(() =>
            {
                if (ReferenceEquals(editing.Editor, field) && !field.IsFocused && RenamingThread == editing)
                    RenamingThread = null;
            });
        });
        window.Post(() =>
        {
            if (!field.IsMounted || editing != RenamingThread || !ReferenceEquals(editing.Editor, field)) return;
            field.Focus();
            if (editing.SelectInitialTitle) field.SelectAll();
            else if (selection is { } caret) field.Select(caret.Anchor, caret.Caret);
            editing.SelectInitialTitle = false;
        });
        return field;
    }
}
