using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using Fuju.Accessibility;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node? modelPickerAnchor;
    // Provider/status events rebuild their composer chip while an open menu still owns images and focus.
    private Fuju.Scope? conversationScope;

    private Task ChooseConversationModel(string initialSearch = "")
    {
        if (SessionStatus == null || !ComposerEditable || WindowHost is not { } host ||
            conversationScope is not { IsDisposed: false }) return Task.CompletedTask;
        var lifetime = new Fuju.Scope(conversationScope, this);
        return lifetime.Run(() => BuildConversationModelPicker(host, lifetime, initialSearch));
    }

    private void ToggleFavorite(ConversationModel model)
    {
        if (!ComposerEditable || Field(Scope, "type") != "full") return;
        if (model.Collaboration is { } id)
        {
            var current = Elements(Settings?["collaborations"]).FirstOrDefault(team => Field(team, "id") == id);
            if (current?.DeepClone() is not JsonObject team || Flag(team, "favorite") != model.Favorite) return;
            team["favorite"] = !model.Favorite;
            PatchSetting("save_collaboration", team);
            return;
        }
        if (model.Model != null)
            Command("toggle_favorite_model", new() { ["provider"] = model.Provider, ["profile_id"] = model.Profile,
                ["acp_agent_id"] = model.Acp, ["model"] = model.Model });
    }

    private Task BuildConversationModelPicker(WindowHost host, Fuju.Scope lifetime, string initialSearch)
    {
        string session = SessionId;
        bool limited = Field(Scope, "type") == "space", compact = Design.Compact;
        var filter = new Signal<string>(initialSearch);
        var sources = PickerSources();
        long revision = ConversationControlsRevision;
        ModelSource[] Sources()
        {
            if (revision == ConversationControlsRevision) return sources;
            revision = ConversationControlsRevision;
            return sources = PickerSources();
        }
        string active = ModelGroup(Field(SessionStatus, "provider"), (string?)SessionStatus?["requested_profile_id"],
            (string?)SessionStatus?["acp_agent_id"]);
        if (SessionStatus?["collaboration_id"] is { } collaboration &&
            sources.FirstOrDefault(group => group.Key == "collaboration")?.Models.Any(model =>
                model.Collaboration == collaboration.ToString() && !model.Favorite) == true) active = "collaboration";
        else if (sources.Any(source => source.Key == "favorites" && source.Models.Length > 0)) active = "favorites";
        var selectedGroup = new Signal<string>(active);
        ModelSource? SelectedSource()
        {
            var groups = Sources();
            return groups.FirstOrDefault(g => g.Key == selectedGroup.Value) ??
                groups.FirstOrDefault(g => g.Provider != null) ?? groups.FirstOrDefault();
        }
        var selected = new Signal<int>(-1);
        ConversationModel[] visible = [];
        ListNode? options = null;
        Node? layer = null;
        var completion = new TaskCompletionSource();
        CancellationTokenRegistration cancelled = default;
        void Close()
        {
            if (completion.Task.IsCompleted || layer == null) return;
            host.RemoveOverlay(layer);
            cancelled.Dispose();
            lifetime.Dispose();
            completion.TrySetResult();
        }
        void Refresh(ModelSource source)
        {
            if (limited || source.Provider == null || !ComposerEditable) return;
            if (source.Agent != null) Command("refresh_acp_catalog", new() { ["id"] = source.Agent });
            else Command("refresh_models", new() { ["provider"] = source.Provider });
        }
        void Choose(ConversationModel model)
        {
            if (session == SessionId && ComposerEditable && SelectedSource()?.Models.Contains(model) == true)
            {
                var request = model.Selection(session);
                Command(request.Type, request.Args);
            }
            Close();
        }
        var input = TextField(() => filter.Value, value => filter.Value = value).Placeholder(L("composer.search_models"))
            .TestId("model-search").AccessibleName(L("composer.search_models")).FontSize(compact ? 16 : 14).Padding(12, 4).Height(44)
            .Background(Color.Transparent).Border(0, Color.Transparent)
            .Focused(s => s.Background(Color.Transparent).Border(0, Color.Transparent));
        void SelectSource(ModelSource source)
        {
            selectedGroup.Value = source.Key;
            if (!compact) input.Focus();
        }
        Node Rail()
        {
            float side = compact ? 44 : 32;
            var rail = Column().Gap(2).Padding(4, 6).Width(side + 10).AlignItems(Align.Center);
            foreach (var source in Sources())
            {
                var glyph = Design.Icon(source.Glyph, 16).TestId("model-source-" + source.Key);
                if (source.Color == 0) glyph.Foreground(Design.Muted);
                else glyph.Foreground(Color.Hex(source.Color));
                bool active = SelectedSource()?.Key == source.Key;
                var item = Row(glyph).AlignItems(Align.Center).Justify(Justify.Center).Width(side).Height(side).CornerRadius(8)
                    .Hover(s => s.Background(Design.Hover)).AccessibleName(source.Label).ToolTip(source.Label)
                    .Role(SemanticRole.Button).Semantics(s => s.Selected(active)).Clickable(() => SelectSource(source));
                if (active) item.Background(Design.Active);
                rail.Add(item);
            }
            return ScrollView(rail).Width(side + 12).AccessibleName(L("composer.model_sources"));
        }
        Node RowFor(ConversationModel model, int index, bool favorites)
        {
            if (SessionStatus is not {} status) return Spacer();
            var running = (string?)status["running_model"];
            var requested = (string?)status["requested_model"];
            bool current = model.Matches(status, running);
            bool pending = model.Model != null && requested != null && running != requested && model.Matches(status, requested);
            var name = Row(Text(model.Label).FontSize(compact ? 16 : 14).LineHeight(20).MaxLines(1).Grow().MinWidth(0))
                .AlignItems(Align.Center).Gap(6);
            if (current) name.Add(Design.Icon("check", 14).Foreground(Design.Blue));
            if (pending) name.Add(Text(L("permission.pending")).FontSize(12).Color(Design.Muted));
            var labels = Column(name).MinWidth(0).AlignItems(Align.Stretch);
            if (favorites || model.Collaboration != null)
                labels.Add(Text(model.Source).FontSize(12).LineHeight(16).MaxLines(1).Color(Design.Muted));
            if (current && Flag(status, "model_unconfirmed"))
                labels.Add(Text(L("composer.option_sent").Replace("%{harness}", HarnessName(status))).FontSize(12).Wrap().Color(Design.Muted));
            var title = L("composer.model_option").Replace("%{model}", model.Label);
            var choice = Row(labels.Grow()).AlignItems(Align.Center).MinWidth(0).Grow().Padding(8, 4)
                .MinHeight(compact ? 44 : 30).Role(SemanticRole.ListBoxOption).Semantics(s => s.Selected(current))
                .AccessibleName(title).ToolTip(model.Label).TestId("model-option-" + index)
                .Focusable().Clickable(() => Choose(model));
            var row = Row(choice).AlignItems(Align.Center).CornerRadius(8).Padding(0, 0, 4, 0)
                .Background(() => selected.Value == index ? window.Theme.Get(Design.Active) : Color.Transparent)
                .OnPointerMoved(_ => selected.Value = index);
            if (!limited && (model.Model != null || model.Collaboration != null))
                row.Add(Design.IconButton(model.Favorite ? "star-fill" : "star",
                        L(model.Favorite ? "composer.remove_favorite" : "composer.add_favorite"),
                        () => ToggleFavorite(model), 14, compact ? 44 : 26).TestId("model-star-" + index)
                    .Foreground(model.Favorite ? Design.Blue : Design.Muted));
            return row;
        }
        Node Choices()
        {
            var source = SelectedSource();
            string query = filter.Value.Trim();
            options = null;
            visible = source?.Models.Where(m => query.Length == 0 || m.Label.Contains(query, StringComparison.OrdinalIgnoreCase) ||
                m.Model?.Contains(query, StringComparison.OrdinalIgnoreCase) == true).ToArray() ?? [];
            if (source == null || SessionStatus == null) return Text(L("composer.no_models")).FontSize(14).Color(Design.Muted).Padding(12);
            var body = Column().AlignItems(Align.Stretch).Padding(6, 4).Grow();
            var heading = Row(Text(source.Label).FontSize(12).Color(Design.Muted).MaxLines(1).MinWidth(0).Grow())
                .Padding(8, 0).MinHeight(compact ? 44 : 30).AlignItems(Align.Center);
            if (!limited && source.Provider != null)
                heading.Add(Design.IconButton("rotate-ccw", L("providers.refresh"), () => Refresh(source), 12, compact ? 44 : 24));
            if (source.Key == "collaboration")
                heading.Add(Design.IconButton("plus", L("collaborations.new"), () =>
                {
                    Close();
                    window.Post(() => { if (session == SessionId && HasHostSettings) _ = EditCollaboration(null); });
                }, 14, compact ? 44 : 24));
            body.Add(heading);
            if (visible.Length == 0)
            {
                string message = L(source.Key == "collaboration" && source.Models.Length == 0 ? "collaborations.empty" : "composer.no_models");
                if (source.Provider != null && source.Models.Length == 0 && query.Length == 0)
                {
                    if (Flag(Providers?["models_loading"], source.Provider)) message = L("composer.loading_models");
                    else if (Field(Providers?["model_errors"], source.Provider) is { Length: > 0 } error)
                        message = L("composer.models_unlisted").Replace("%{error}", error);
                }
                body.Add(Text(message).FontSize(14).Color(Design.Muted).Padding(8).Wrap());
                return body;
            }
            var items = visible.Select((model, index) => (Model: model, Index: index)).ToArray();
            int current = query.Length > 0 ? -1 : Array.FindIndex(visible,
                m => m.Matches(SessionStatus, (string?)SessionStatus["running_model"]));
            selected.Value = Math.Max(0, current);
            var list = List(() => items, item => item.Index,
                item => RowFor(item.Model, item.Index, source.Key == "favorites"))
                .Gap(2).Grow().MaxHeight(() => Math.Max(1, Math.Min(compact ? 480 : 370,
                    compact ? window.Size.Height * .75f : window.Size.Height - 16) - (compact ? 114 : 84)))
                .Role(SemanticRole.ListBox).AccessibleName(L("composer.model_results"));
            options = list;
            if (current > 0) window.Post(() => { if (list.IsMounted) list.ScrollToIndex(current, ScrollAlignment.Nearest); });
            body.Add(list);
            if (Flag(SessionStatus, "model_pending_restart"))
                body.Add(Text(L("composer.restart_note")).FontSize(12).Color(Design.Muted).Padding(8, 4).Wrap());
            return body;
        }
        input.OnKeyDown(e =>
        {
            if (input.IsComposing || visible.Length == 0) return;
            int index = Math.Clamp(selected.Value, 0, visible.Length - 1);
            if (e.Key == Key.Enter) { e.Handled = true; Choose(visible[index]); return; }
            if (e.Key != Key.ArrowDown && e.Key != Key.ArrowUp) return;
            e.Handled = true;
            int next = (index + visible.Length + (e.Key == Key.ArrowDown ? 1 : -1)) % visible.Length;
            selected.Value = next;
            options?.ScrollToIndex(next, ScrollAlignment.Nearest);
        });
        var content = Row(Dynamic(Rail), Stack().Width(1).Background(Design.Border),
                 Column(input, Stack().Height(1).Background(Design.Border), Dynamic(Choices).Grow()).AlignItems(Align.Stretch).MinWidth(0).Grow())
            .AlignItems(Align.Stretch);
        Node card = compact
            ? Column(ContextSheetHandle(window, Close).TestId("model-handle"), content.Grow()).AlignItems(Align.Stretch)
                .CornerRadius(new CornerRadii(14, 14, 0, 0))
            : content.CornerRadius(14);
        card.Background(Design.Popover).Border(1, Design.Border)
            .Elevation(ThemeElevation.Popup).Clip().Role(SemanticRole.Dialog).AccessibleName(L("mobile.model")).TestId("model-picker");
        var bounds = modelPickerAnchor?.BoundsInWindow ?? CurrentMessageDraft().Editor?.BoundsInWindow ?? default;
        var dismiss = Stack().Background(compact ? window.Theme.Get(Design.Scrim) : Color.Transparent).OnPointerPressed(e => { e.Handled = true; Close(); });
        layer = compact
            ? Stack(dismiss, card.AlignSelf(Align.Stretch, Align.End).Height(() => Math.Min(480, window.Size.Height * .75f)))
            : new ComposerPopoverPlacement(dismiss, card.Height(370), bounds, 370);
        layer.FocusScope(contain: true).Font(Design.Sans).OnKeyDown(e =>
        {
            if (e.Key == Key.Escape && !input.IsComposing) { e.Handled = true; Close(); }
        });
        cancelled = Unmounted.Register(() => host.AppWindow.Post(Close));
        host.ShowOverlay(layer, modal: true);
        Effect.Start(() =>
        {
            if (compact != Design.Compact || session != SessionId || !ComposerEditable || limited != (Field(Scope, "type") == "space")) window.Post(Close);
        });
        if (!compact) input.Focus();
        else layer.Focusable().Focus();
        return completion.Task;
    }
}
