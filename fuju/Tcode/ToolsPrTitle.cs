using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed class PrEditDraft(string initial)
    {
        internal string Initial { get; } = initial;
        internal Signal<string> Text { get; } = new(initial);
        internal Signal<bool> Busy { get; } = new(false);
        internal bool FocusOnOpen { get; set; } = true;
    }

    [State] private partial PrEditDraft? EditingPrTitle { get; set; }

    private void StartPrTitle(JsonNode key, string initial)
    {
        if (ViewOnly || !JsonNode.DeepEquals(key, selectedPrKey) || !ToolBool(prConversation?["permissions"], "update"))
            return;
        var edit = new PrEditDraft(initial);
        EditingPrTitle = edit;
        if (Design.Compact)
            _ = CompactTitle();

        async Task CompactTitle()
        {
            await SettingsDialog(L("pull_requests.compose.edit_title"), close =>
                PrTitleInput(key, edit, () => close(true)), closeButton: false, compactSheet: true);
            if (ReferenceEquals(edit, EditingPrTitle)) EditingPrTitle = null;
        }
    }

    private Node PrTitleInput(JsonNode key, PrEditDraft edit, Action close)
    {
        var field = TextField(() => edit.Text.Value, v => edit.Text.Value = v)
            .AccessibleName(L("pull_requests.compose.edit_title")).MinWidth(0).Grow();
        bool CanSave() => !edit.Busy.Value && !string.IsNullOrWhiteSpace(edit.Text.Value) && !ViewOnly &&
            JsonNode.DeepEquals(key, selectedPrKey) && ToolBool(prConversation?["permissions"], "update");
        async Task Save()
        {
            if (!CanSave()) return;
            edit.Busy.Value = true;
            bool ok = await ApplyPrAction(key, "edit", new() { ["title"] = edit.Text.Value.Trim() });
            edit.Busy.Value = false;
            if (ok && ReferenceEquals(edit, EditingPrTitle)) close();
        }
        field.OnKeyDown(e =>
        {
            if (e.Key == Key.Escape) { e.Handled = true; close(); }
            if (e.Key == Key.Enter) { e.Handled = true; _ = Save(); }
        });
        window.Post(() =>
        {
            if (edit.FocusOnOpen && field.IsMounted)
            {
                edit.FocusOnOpen = false;
                field.Focus();
                field.SelectAll();
            }
        });
        var cancel = SubtleButton(L("pull_requests.compose.cancel"), close);
        var save = AccentButton(L("pull_requests.compose.save"), () => _ = Save()).Enabled(CanSave);
        if (Design.Compact) return Column(field, Row(cancel, save).Justify(Justify.End).Gap(4)).AlignItems(Align.Stretch).Gap(8);
        return Row(field, cancel, save).AlignItems(Align.Center).Grow().Gap(4);
    }
}
