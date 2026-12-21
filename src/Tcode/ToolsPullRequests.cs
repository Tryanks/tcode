using System.Text.Json.Nodes;
using Fuju;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] public partial string PullRequestComment { get; set; } = "";
    [State] public partial long PullRequestVersion { get; set; }
    [State] public partial string PullRequestFile { get; set; } = "";

    [State] private partial bool PrShowConversation { get; set; }
    [State] private partial bool PrShowsTools { get; set; }
    private readonly Dictionary<string, (string? Code, string Message)> prReadErrors = new(StringComparer.Ordinal);
    private JsonNode? selectedPrKey;
    private JsonNode? prConversation;
    private JsonNode? prActionState;
    private readonly List<JsonNode> prFiles = [];
    private string? prFilesCursor;
    private long prGeneration;
    private Task<JsonNode?>? prActionPending;
    private string prBase = "", prHead = "";
    private readonly HashSet<string> prViewed = new(StringComparer.Ordinal);

    private void ClearPullRequests()
    {
        prGeneration++;
        prReadErrors.Clear();
        focusPrComment = null;
        EditingPrTitle = null;
        prCommentEdits.Clear();
        ResetPrFileList();
        PrShowConversation = PrShowsTools = false;
        selectedPrKey = prConversation = prActionState = null;
        prFiles.Clear();
        prFilesLoaded = false;
        prViewed.Clear();
        prBase = prHead = "";
        prFilesCursor = null;
        PullRequestComment = PullRequestFile = "";
        PullRequestVersion++;
    }

    private Node PullRequestsView(bool webCover = false, Action? dismissSheet = null)
    {
        var state = new Signal<(string Session, bool ViewOnly, bool Paused)>(default);
        var requests = new Signal<JsonNode?>(null);
        var tools = new Signal<JsonNode?>(null);
        Effect.Start(() =>
        {
            _ = Revision;
            var meta = SessionMeta;
            state.Value = (SessionId, ViewOnly, ToolBool(meta, "pull_request_watches_paused"));
            if (!JsonNode.DeepEquals(requests.Peek(), meta?["pull_requests"])) requests.Value = meta?["pull_requests"];
            if (!JsonNode.DeepEquals(tools.Peek(), SessionStatus?["injected_tools"])) tools.Value = SessionStatus?["injected_tools"];
        });
        return Dynamic(() =>
        {
            _ = PullRequestVersion;
            _ = LanguageRevision;
            _ = state.Value;
            return PullRequestContent(requests.Value, tools, webCover, dismissSheet);
        });
    }

    private Node PullRequestContent(JsonNode? requests, Signal<JsonNode?> tools, bool webCover, Action? dismissSheet)
    {
        var links = ToolItems(requests).Where(link => ToolString(link, "source") != "dismissed").ToList();
        if (dismissSheet == null && selectedPrKey is JsonNode detail) return PrDetails(detail);
        var linkButton = ViewOnly ? null : Row(Design.Icon("plus", 14), Text(L("pull_requests.link_menu")).FontSize(14))
            .Gap(5).Padding(10, 2).Border(1, Design.Border).CornerRadius(7).AlignItems(Align.Center)
            .Clickable(() => _ = PromptPullRequest()).AccessibleName(L("pull_requests.link_menu"));
        if (webCover && linkButton != null) linkButton.Height(28).Padding(12, 0).Gap(6);
        Node Inspector() => Dynamic(() =>
        {
            if (tools.Value is not JsonObject injected) return Column();
            var label = L("pull_requests.agent_sees");
            return Column(Row(Design.Icon("bot", 13), Text(label).FontSize(12).Color(Design.Muted))
                .AlignItems(Align.Center).Gap(5).Padding(12, 0).Height(32)
                .Clickable(() => PrShowsTools = !PrShowsTools).AccessibleName(label),
                Show(() => PrShowsTools, () => ScrollView(AgentToolsBody(injected).Padding(12, 4))
                    .Grow())).AlignItems(Align.Stretch).Grow(() => PrShowsTools && !Design.Compact ? 1 : 0);
        });
        if (links.Count == 0)
        {
            var empty = Column().Grow().AlignItems(Align.Stretch);
            if (webCover) empty.Add(Spacer().Height(16));
            empty.Add(ToolEmpty("git-pull-request", "pull_requests.empty_title", "pull_requests.empty_desc", linkButton, webCover));
            empty.Add(Inspector());
            return empty;
        }
        bool compact = Design.Compact;
        var list = Column().Gap(4).Padding(compact ? 0 : 8).AlignItems(Align.Stretch);
        foreach (var link in links)
        {
            if (link["key"] is not JsonNode key) continue;
            if (compact)
            {
                list.Add(CompactPullRequestRow(link, key, dismissSheet));
                continue;
            }
            var snapshot = link["snapshot"];
            string title = ToolString(snapshot, "title");
            var label = Row(Design.Icon("git-pull-request", 14).Foreground(Design.Positive), Text("#" + key["number"]).Font(Design.Mono).FontSize(12),
                Text(title).FontSize(14).MaxLines(1).Grow()).AlignItems(Align.Center).Gap(6);
            foreach (var badge in PrBadges(snapshot, false)) label.Add(badge);
            var actions = PrLinkMenu(link, key);
            label.Add(Design.IconButton("ellipsis", L("pull_requests.actions_for").Replace("%{number}", key["number"]?.ToString()), () => { }, 13, 24)
                .MenuFlyout(actions));
            string sections = string.Join("  ·  ", new[] { L("pull_requests.source_" + ToolString(link, "source")), ToolString(snapshot?["author"], "login"),
                snapshot == null ? "" : ToolString(snapshot, "head_branch") + " → " + ToolString(snapshot, "base_branch") }.Where(v => v.Length > 0));
            var info = Row(Text(sections).FontSize(12).Color(Design.Muted).MaxLines(1));
            if (snapshot?["additions"] != null) info.Add(Text("  +" + snapshot["additions"]).FontSize(12).Color(Design.Positive));
            if (snapshot?["deletions"] != null) info.Add(Text(" −" + snapshot["deletions"]).FontSize(12).Color(Design.Negative));
            list.Add(Column(label, info.Padding(20, 0)).AlignItems(Align.Stretch).Padding(10, 4).CornerRadius(8)
                .Hover(style => style.Background(Design.Hover)).Clickable(() => _ = ReadPullRequest(key)).AccessibleName(title).ContextMenu(actions));
        }
        int open = links.Count(link => ToolString(link["snapshot"], "state") == "open");
        string summary = L("pull_requests.summary_open").Replace("%{count}", open.ToString()) + " · " +
            L("pull_requests.summary_linked").Replace("%{count}", links.Count.ToString());
        long synced = links.Select(link => (long?)link["snapshot"]?["synced_at"] ?? 0).Max();
        if (synced > 0) summary += " · " + L("pull_requests.summary_synced").Replace("%{ago}", ThreadAge(synced));
        Node? monitoring = null;
        if (!ViewOnly && links.Any(link => link["watch"] != null))
        {
            bool paused = ToolBool(SessionMeta, "pull_request_watches_paused");
            string glyph = paused ? "play" : "pause";
            string label = L(paused ? "pull_requests.resume_monitoring" : "pull_requests.pause_monitoring");
            void Toggle() => Command("set_pull_request_watches_paused", new() { ["session_id"] = SessionId, ["paused"] = !paused });
            monitoring = compact
                ? Row(Design.Icon(glyph, 14), Text(label).FontSize(14)).Gap(6).Height(28).AlignItems(Align.Center)
                    .Justify(Justify.Center).Border(1, Design.Border).CornerRadius(8).Clickable(Toggle).AccessibleName(label)
                : Design.IconButton(glyph, label, Toggle);
        }
        if (compact)
        {
            var content = Column(list, Text(summary).FontSize(14).LineHeight(20).Color(Design.Muted).MaxLines(1), Inspector())
                .Gap(12).AlignItems(Align.Stretch);
            if (monitoring != null) content.Add(monitoring);
            if (linkButton != null) content.Add(linkButton.Height(24).Justify(Justify.Center));
            return content;
        }
        var footer = Row(Text(summary).FontSize(12).Color(Design.Muted).MaxLines(1).Grow())
            .Height(39).Padding(8, 0).Gap(6).AlignItems(Align.Center);
        if (monitoring != null) footer.Add(monitoring);
        if (!ViewOnly) footer.Add(Row(Design.Icon("plus", 13), Text(L("pull_requests.link_short")).FontSize(14))
            .AlignItems(Align.Center).Gap(2).Padding(5, 0).CornerRadius(8).Border(1, Design.Border).Clickable(() => _ = PromptPullRequest()));
        return Column(ScrollView(list).Grow(), Inspector(), Spacer().Height(1).Background(Design.Border), footer).AlignItems(Align.Stretch).Grow();
    }

    private MenuEntry[] PrLinkMenu(JsonNode link, JsonNode key)
    {
        var actions = new List<MenuEntry>();
        if (link["url"] is JsonNode url) actions.Add(MenuFlyoutItem(L("pull_requests.media.open_in_browser"), () => _ = OpenExternal(url.ToString())));
        if (JsonNode.DeepEquals(key, selectedPrKey) && link["snapshot"] is { } snapshot && prActionState is { } state)
        {
            actions.AddRange(PrLifecycle(key, link, snapshot, state));
        }
        if (!ViewOnly)
        {
            bool watched = link["watch"] != null;
            actions.Add(MenuFlyoutItem(L(watched ? "pull_requests.stop_watching" : "pull_requests.watch"), () =>
                Command("watch_pull_request", new() { ["session_id"] = SessionId, ["key"] = key.DeepClone(), ["watching"] = !watched })));
            actions.Add(MenuFlyoutItem(L("pull_requests.unlink"), () => _ = Unlink()));
        }
        return actions.ToArray();
        async Task Unlink()
        {
            var session = SessionId;
            var result = await SendCommand("unlink_pull_request", PrTarget(key));
            if (result != null && SessionId == session && JsonNode.DeepEquals(key, selectedPrKey)) ClearPullRequests();
        }
    }

    private IEnumerable<Node> PrBadges(JsonNode? snapshot, bool labels)
    {
        foreach (var (field, prefix, icon) in new[] { ("checks_state", "checks_", "circle-check"), ("review_decision", "review_", "badge-check") })
        {
            string state = ToolString(snapshot, field);
            if (state.Length == 0) continue;
            string label = L("pull_requests." + prefix + state);
            var tone = state is "passing" or "approved" ? Design.Positive : state is "failing" or "changes_requested" ? Design.Negative : Design.Warning;
            var row = Row(Design.Icon(icon, 14).Foreground(tone)).AlignItems(Align.Center).Gap(4).ToolTip(label);
            if (labels) row.Add(Text(label).FontSize(Design.Compact ? 14 : 12).LineHeight(Design.Compact ? 20 : 16));
            yield return row;
        }
    }

    private void RefreshReview(JsonNode key)
    {
        var generation = prGeneration;
        window.Post(() =>
        {
            if (generation == prGeneration && JsonNode.DeepEquals(key, selectedPrKey) && !Unmounted.IsCancellationRequested)
                _ = ReadPullRequest(key, true);
        });
    }

    private Node PrDetails(JsonNode key)
    {
        var link = ToolItems(SessionMeta?["pull_requests"]).FirstOrDefault(item => JsonNode.DeepEquals(item["key"], key));
        var snapshot = link?["snapshot"];
        var back = Row(Design.Icon("chevron-left", 13), Text(L("pull_requests.detail.back")).FontSize(16)).AlignItems(Align.Center)
            .Gap(4).Clickable(ClearPullRequests).AccessibleName(L("pull_requests.detail.back_tooltip"));
        bool compact = Design.Compact;
        var primary = PrPrimary(key, link, snapshot);
        var bar = Row(back, Spacer().Grow());
        if (!compact && primary != null) bar.Add(primary);
        bar.Add(Design.IconButton("refresh-cw", L("pull_requests.detail.refresh_unloaded"), () => RefreshReview(key), 14));
        if (link?["url"] is { } url) bar.Add(Design.IconButton("external-link", L("pull_requests.media.open_in_browser"), () => _ = OpenExternal(url.ToString()), 14));
        if (link != null) bar.Add(Design.IconButton("ellipsis", L("pull_requests.actions_for").Replace("%{number}", key["number"]?.ToString()), () => { }, 14)
            .MenuFlyout(PrLinkMenu(link, key)));
        int secondaryFont = compact ? 14 : 12, secondaryHeight = compact ? 20 : 16;
        var details = Column().AlignItems(Align.Stretch);
        string state = ToolBool(snapshot, "is_draft") ? "draft" : (string?)snapshot?["state"] ?? "unknown";
        var (icon, tone) = state switch
        {
            "open" => ("git-pull-request", Design.Positive),
            "merged" => ("git-merge", Design.Merged),
            "closed" => ("git-pull-request-closed", Design.Danger),
            "draft" => ("git-pull-request-draft", Design.Muted),
            _ => ("git-pull-request", Design.Muted),
        };
        string title = (string?)snapshot?["title"] ?? ToolString(key, "repository");
        var heading = Row(Design.Icon(icon, 16).Foreground(tone)).Gap(8).AlignItems(Align.Center);
        if (!compact && EditingPrTitle is { } editing)
            heading.Add(PrTitleInput(key, editing, () => EditingPrTitle = null));
        else
        {
            heading.Add(Text(title).FontSize(16).LineHeight(24).FontWeight(500).Wrap().Grow());
            if (!ViewOnly && ToolBool(prConversation?["permissions"], "update"))
            {
                var edit = Design.IconButton("pencil", L("pull_requests.compose.edit_title"), () => StartPrTitle(key, title), 14);
                if (!compact) edit.Opacity(0).Hover(s => s.Opacity(1)).FocusVisible(s => s.Opacity(1)).InteractionStateFrom(heading);
                heading.Add(edit);
            }
        }
        var metadata = Wrap(Text("#" + key["number"]).Font(Design.Mono).FontSize(secondaryFont)
                .LineHeight(secondaryHeight).Color(Design.Muted),
            Text(L("pull_requests.state_" + state)).FontSize(12).LineHeight(16).FontWeight(500)
                .Color(tone).Padding(8, 1).CornerRadius(6).Background(window.Theme.Get(tone).WithAlpha(.1f)))
            .Gap(8, 2).AlignItems(Align.Center);
        if ((string?)snapshot?["author"]?["login"] is { Length: > 0 } author)
        {
            string initial = System.Globalization.StringInfo.GetNextTextElement(author).ToUpperInvariant();
            var avatar = Row(Text(initial).FontSize(8).FontWeight(500).Color(Design.Muted)).Width(16).Height(16)
                .AlignItems(Align.Center).Justify(Justify.Center).CornerRadius(8).Background(Design.MutedSurface);
            metadata.Add(Row(avatar, Text(author).FontSize(secondaryFont).LineHeight(secondaryHeight).Color(Design.Muted))
                .Gap(4).AlignItems(Align.Center));
        }
        if (snapshot != null)
            metadata.Add(Text(ToolString(snapshot, "base_branch") + " ← " + ToolString(snapshot, "head_branch"))
                .Font(Design.Mono).FontSize(secondaryFont).LineHeight(secondaryHeight).MaxWidth(320).MaxLines(1).Color(Design.Muted));
        var header = Column(heading, metadata).AlignItems(Align.Stretch).Gap(4).Padding(compact ? 16 : 8, 8);
        var badges = PrBadges(snapshot, true).ToArray();
        if (state == "open" && badges.Length != 0) header.Add(Row(badges).Gap(8).AlignItems(Align.Center));
        details.Add(header);
        if (compact && primary != null) details.Add(Column(primary).AlignItems(Align.Stretch).Padding(16, 0, 16, 8));

        Node Segment(string label, bool conversation)
        {
            bool selected = PrShowConversation == conversation;
            var node = Row(Text(label).FontSize(compact ? 16 : 14).Color(selected ? Design.Ink : Design.Muted))
                .Height(compact ? 44 : 28).Grow().AlignItems(Align.Center).Justify(Justify.Center).CornerRadius(7);
            if (selected) node.Background(Design.Popover);
            return node.Clickable(() => PrShowConversation = conversation).AccessibleName(label);
        }
        string fileLabel = snapshot?["changed_files"] is { } n ? L("pull_requests.detail.files_count").Replace("%{count}", n.ToString()) : L("pull_requests.detail.files");
        string conversationLabel = L("pull_requests.detail.conversation");
        if (prConversation != null)
        {
            int count = ToolItems(prConversation["comments"]).Count(c => c["review_state"] == null || !string.IsNullOrWhiteSpace((string?)c["body"]));
            conversationLabel = L("pull_requests.detail.conversation_count").Replace("%{count}", count.ToString());
        }
        var tabs = Row(Row(Segment(fileLabel, false), Segment(conversationLabel, true)).Padding(2).CornerRadius(8)
            .Background(Design.Secondary).Grow()).AlignItems(Align.Center).Gap(compact ? 8 : 4)
            .Padding(compact ? 16 : 8, compact ? 8 : 4);
        if (!PrShowConversation && snapshot?["additions"] != null && snapshot["deletions"] != null)
            tabs.Add(Row(Text("+" + snapshot["additions"]).FontSize(secondaryFont).Color(Design.Positive),
                Text("−" + snapshot["deletions"]).FontSize(secondaryFont).Color(Design.Negative)).Gap(4));
        details.Add(tabs);
        string section = PrShowConversation ? "conversation" : "files";
        if (prReadErrors.TryGetValue(section, out var failure) && failure.Code is
            "pull_request_no_credential" or "pull_request_host_disabled" or "pull_request_not_found")
        {
            details.Add(PrUnavailable(key, link, failure.Code));
        }
        else if (failure.Message != null)
        {
            var danger = window.Theme.Get(Design.Danger);
            var retry = Row(Text(L("pull_requests.detail.retry")).FontSize(16)).Padding(6, 0)
                .Height(20).AlignItems(Align.Center).CornerRadius(7).Border(1, Design.Border)
                .Clickable(() => _ = ReadPullRequest(key)).AlignSelf(Align.Start);
            var notice = Column(Text(L("pull_requests." + section + ".load_failed")).FontSize(16).LineHeight(24).FontWeight(500),
                Text(failure.Message).FontSize(secondaryFont).LineHeight(secondaryHeight).Color(Design.Muted).Wrap(), retry)
                .AlignItems(Align.Stretch).Gap(8).Padding(12, 10).CornerRadius(9)
                .Background(danger.WithAlpha(.12f)).Border(1, danger.WithAlpha(.22f));
            details.Add(Column(notice).AlignItems(Align.Stretch).Padding(12));
        }
        if (PrShowConversation && prConversation != null) details.Add(PrDiscussion(key, prConversation));
        bool fileList = !PrShowConversation && prFiles.Count > 0;
        if (fileList) details.Add(PrFileList(key));
        else if (!PrShowConversation && prFilesLoaded && !prReadErrors.ContainsKey("files"))
            details.Add(ToolEmpty("file", "pull_requests.files.empty_title"));
        if (!PrShowConversation && prFilesCursor is not null)
            details.Add(Button(L("pull_requests.detail.files"), () => NextPrFiles(key, prGeneration)));
        if (Design.Compact)
        {
            Node refresh = Design.IconButton("refresh-cw", L("pull_requests.detail.refresh_unloaded"),
                () => RefreshReview(key), 16);
            var actions = new List<Node> { refresh };
            if (link != null)
                actions.Add(Design.IconButton("ellipsis", L("pull_requests.actions_for").Replace("%{number}", key["number"]?.ToString()),
                    () => { }, 16).MenuFlyout(PrLinkMenu(link, key)));
            return Column(CompactToolHeader("#" + key["number"], L("chat.panels"), ClearPullRequests, actions.ToArray()),
                fileList ? details.Grow() : ScrollView(details).Grow()).AlignItems(Align.Stretch).Grow();
        }
        return Column(bar.AlignItems(Align.Center).Height(39).Padding(8, 0), Spacer().Height(1).Background(Design.Border),
            fileList ? details.Grow() : ScrollView(details).Grow()).AlignItems(Align.Stretch).Grow();
    }

    private Node PrUnavailable(JsonNode key, JsonNode? link, string code)
    {
        var (hostName, noun) = PrHost(key);
        bool missing = code == "pull_request_not_found";
        var title = missing ? L("pull_requests.detail.unavailable_title")
            .Replace("%{pr_title}", L("pull_requests.noun_title." + noun)).Replace("%{number}", ToolString(key, "number"))
            : L("pull_requests.detail.no_credential_title").Replace("%{host_name}", hostName)
                .Replace("%{pr}", L("pull_requests.noun." + noun));
        var message = Column(Design.Icon(missing ? "git-pull-request" : "lock", 24).Foreground(Design.Muted),
            Text(title).FontSize(18).LineHeight(28).FontWeight(600).Wrap().MaxWidth(280).TextAlign(TextAlignment.Center))
            .Padding(24).Gap(8).Grow().Justify(Justify.Center).AlignItems(Align.Center);
        if (missing)
        {
            message.Add(Text(L("pull_requests.detail.unavailable_desc")).FontSize(14).LineHeight(20).Color(Design.Muted)
                .Wrap().MaxWidth(280).TextAlign(TextAlignment.Center));
            var actions = Row(AlertButton(L("pull_requests.detail.retry"), () => _ = ReadPullRequest(key), outline: true)).Gap(8);
            if ((string?)link?["url"] is { Length: > 0 } url)
                actions.Add(Row(Text(L("pull_requests.open_on_host").Replace("%{host_name}", hostName)).FontSize(14))
                    .AlignItems(Align.Center).Height(24).Padding(8, 0).CornerRadius(6)
                    .Hover(style => style.Background(Design.Hover)).Clickable(() => _ = OpenExternal(url)));
            message.Add(actions);
        }
        return message;
    }

    private JsonObject PrTarget(JsonNode key) =>
        new() { ["session_id"] = SessionId, ["key"] = key.DeepClone() };

    private async Task PromptPullRequest(string? target = null)
    {
        string session = target ?? SessionId;
        if (session.Length == 0 || ViewOnly) return;
        var pending = new Signal<bool>(false);
        await SettingsDialog(L("pull_requests.dialog_title"), close =>
        {
            var reference = new Signal<string>("");
            var error = new Signal<string>("");
            var field = CollaborationField(TextField(() => reference.Value, value =>
            {
                reference.Value = value;
                error.Value = "";
            }).ClearButton(false).Placeholder(L("pull_requests.dialog_placeholder")), 1, 1)
                .AccessibleName(L("pull_requests.dialog_placeholder")).Enabled(() => !pending.Value);

            async Task Submit()
            {
                if (pending.Value || ViewOnly) return;
                if (string.IsNullOrWhiteSpace(reference.Value)) { error.Value = L("pull_requests.error_blank"); return; }
                pending.Value = true;
                error.Value = "";
                var current = connection;
                string? failure = null;
                try
                {
                    var result = await DispatchCommand(current, "link_pull_request",
                        new JsonObject { ["session_id"] = session, ["reference"] = reference.Value }).ConfigureAwait(false);
                    if (result == null) failure = L("pull_requests.result.connection_lost");
                }
                catch (Connection.Rejected ex)
                {
                    failure = ex.Code switch
                    {
                        "pull_request_invalid_reference" => L("pull_requests.error_unrecognized"),
                        "pull_request_no_repository" => L("pull_requests.error_no_repository"),
                        _ => L("pull_requests.link_failed").Replace("%{reason}", ex.Message)
                    };
                }
                catch (OperationCanceledException) when (Unmounted.IsCancellationRequested) { return; }
                catch (Exception ex) { failure = L("pull_requests.link_failed").Replace("%{reason}", ex.Message); }
                window.Post(() =>
                {
                    if (!field.IsMounted) return;
                    pending.Value = false;
                    if (failure == null) close(true);
                    else error.Value = failure;
                });
            }

            field.OnKeyDown(e => { if (e.Key == Key.Enter) { e.Handled = true; _ = Submit(); } });
            window.Post(() => { if (field.IsMounted) field.Focus(); });
            string Description()
            {
                _ = ToolRevision;
                return session == SessionId && (string?)gitStatus?["status"]?["github_repository"] is { Length: > 0 } repository
                    ? L("pull_requests.dialog_desc_repo").Replace("%{repository}", repository) : L("pull_requests.dialog_desc_url");
            }
            bool CanSubmit() => !pending.Value && !string.IsNullOrWhiteSpace(reference.Value);
            var cancel = AlertButton(L("sidebar.cancel"), () => close(false), outline: true).Enabled(() => !pending.Value);
            var submit = Dynamic(() => AlertButton(L(pending.Value ? "pull_requests.dialog_linking" : "pull_requests.dialog_link"),
                    () => _ = Submit(), primary: true).Height(24).Padding(10, 0)
                .Enabled(CanSubmit).Opacity(() => CanSubmit() ? 1f : .5f));
            return Column(Text(Description).FontSize(Design.Compact ? 16 : 14).LineHeight(Design.Compact ? 24 : 20)
                    .Color(Design.Muted).Wrap(),
                field, Text(() => error.Value).FontSize(12).LineHeight(16).MinHeight(16).Color(Design.Negative).Wrap(),
                Row(cancel, submit).Justify(Justify.End).AlignItems(Align.Center).Gap(8)).AlignItems(Align.Stretch).Gap(12);
        }, locked: () => pending.Value);
    }

    private async Task<JsonNode?> PrRead(JsonNode key, string type, JsonObject? args = null, Action<string>? onError = null)
    {
        var data = PrTarget(key);
        var read = new JsonObject { ["type"] = type };
        if (args is not null)
            read["content"] = args;
        data["read"] = read;
        var current = connection;
        if (current == null || !Online) return null;
        long generation = prGeneration;
        try
        {
            var response = await current.RequestAsync("query", "pull_request", data, Unmounted).ConfigureAwait(false);
            return response?["content"]?["response"]?["content"];
        }
        catch (OperationCanceledException) when (Unmounted.IsCancellationRequested || current.Closed) { return null; }
        catch (Exception ex)
        {
            window.Post(() =>
            {
                if (generation != prGeneration || !Current(current)) return;
                if (type is "files" or "conversation" or "action_state" or "viewed_files")
                {
                    prReadErrors[type] = ((ex as Connection.Rejected)?.Code, ex.Message);
                    PullRequestVersion++;
                }
                else if (onError != null) onError(ex.Message);
                else Error = ex.Message;
            });
            return null;
        }
    }

    private async Task ReadPullRequest(JsonNode key, bool refresh = false)
    {
        var generation = ++prGeneration;
        if (!JsonNode.DeepEquals(key, selectedPrKey)) { prCommentEdits.Clear(); EditingPrTitle = null; PullRequestComment = ""; PrShowConversation = false; ResetPrFileList(); }
        prReadErrors.Clear();
        selectedPrKey = key;
        prFiles.Clear();
        prFilesLoaded = false;
        prViewed.Clear();
        prBase = prHead = "";
        prFilesCursor = null;
        prConversation = prActionState = null;
        PullRequestFile = "";
        PullRequestVersion++;
        if (refresh)
            await SendCommand("refresh_pull_request", PrTarget(key));
        if (generation != prGeneration)
            return;
        var conversation = PrRead(key, "conversation");
        var state = PrRead(key, "action_state");
        var viewed = PrRead(key, "viewed_files");
        await Task.WhenAll(conversation, state, viewed, NextPrFiles(key, generation)).ConfigureAwait(false);
        var readFiles = await viewed;
        var discussion = await conversation;
        var actions = await state;
        window.Post(() =>
        {
            if (generation != prGeneration) return;
            foreach (var pair in ToolItems(readFiles?["files"]).OfType<JsonArray>())
                if (pair.Count == 2 && pair[1]?.ToString() == "viewed") prViewed.Add(pair[0]!.ToString());
            prConversation = discussion;
            prActionState = actions;
            PullRequestVersion++;
        });
    }

    private async Task NextPrFiles(JsonNode key, long generation)
    {
        var result = await PrRead(key, "files", new() { ["cursor"] = prFilesCursor }).ConfigureAwait(false);
        if (result == null) return;
        window.Post(() =>
        {
            if (generation != prGeneration) return;
            prBase = ToolString(result, "base");
            prHead = ToolString(result, "head");
            prFiles.AddRange(ToolItems(result["files"]));
            prFilesLoaded = true;
            prFilesCursor = (string?)result["next_cursor"];
            PullRequestVersion++;
        });
    }

    private Task<bool> ApplyPrAction(JsonNode key, string type, JsonObject? content = null) =>
        conversationScope is { IsDisposed: false } scope
            ? scope.Run(() => RunPrAction(key, type, content))
            : Task.FromResult(false);

    private async Task<bool> RunPrAction(JsonNode key, string type, JsonObject? content)
    {
        if (ViewOnly || prActionPending is { IsCompleted: false } || !JsonNode.DeepEquals(key, selectedPrKey))
            return false;
        var generation = prGeneration;
        var data = PrTarget(key);
        var action = new JsonObject { ["type"] = type };
        if (content is not null)
            action["content"] = content;
        data["action"] = action;
        prActionPending = SendCommand("run_pull_request_action", data);
        var response = await prActionPending;
        if (type == "merge")
        {
            var status = new RuntimeText(locale).Merge(key, response?["content"]);
            NotifyRuntime(status.Message, status.Severity);
            if (generation == prGeneration) _ = ReadPullRequest(key);
            return status.Applied;
        }
        if (response is null || generation != prGeneration)
            return false;
        var result = response["content"];
        if (ToolString(result, "type") is "rejected" or "partial" or "failed" or "uncertain" or "merge_unconfirmed" or "rebase_stopped")
        {
            Error = result!.ToJsonString();
            return false;
        }
        if (type == "comment")
            PullRequestComment = "";
        await ReadPullRequest(key);
        return true;
    }

    private Node PrDiscussion(JsonNode key, JsonNode discussion)
    {
        var column = Column(PrMetadata(key, discussion)).AlignItems(Align.Stretch).Gap(0);
        foreach (var item in new[] { discussion["description"] }.Concat(ToolItems(discussion["comments"])))
            if (item is not null)
                column.Add(PrComment(key, item, ReferenceEquals(item, discussion["description"])));
        foreach (var thread in ToolItems(discussion["threads"]))
        {
            var replies = Column(Text(ToolString(thread, "path")).Font(CodeFont)).Gap(4);
            foreach (var item in ToolItems(thread["comments"]))
                replies.Add(PrComment(key, item, thread: thread));
            if (thread["replies_after"] is JsonNode cursor)
                replies.Add(Button(L("pull_requests.conversation.more_replies_unknown"), async () =>
                {
                    var generation = prGeneration;
                    var page = await PrRead(key, "thread_replies", new() { ["thread_id"] = ToolString(thread, "id"), ["after"] = cursor.ToString() });
                    if (generation != prGeneration || page == null || ToolString(thread,"replies_after") != cursor.ToString()) return;
                    if (thread["comments"] is JsonArray comments)
                        foreach (var item in ToolItems(page["comments"])) comments.Add(item.DeepClone());
                    thread["replies_after"] = page["after"]?.DeepClone();
                    PullRequestVersion++;
                }));
            if (!ViewOnly && ToolBool(thread, "viewer_can_reply"))
                replies.Add(Button(L("pull_requests.compose.reply"), () => PrEditText(key, "pull_requests.compose.reply", "", text =>
                    ApplyPrAction(key, "reply_to_thread", new() { ["thread_id"] = ToolString(thread, "id"), ["body"] = text }))));
            if (!ViewOnly && ToolBool(thread, "viewer_can_resolve"))
            {
                bool resolved = ToolBool(thread, "resolved");
                replies.Add(Button(L(resolved ? "pull_requests.compose.unresolve" : "pull_requests.compose.resolve"),
                    () => ApplyPrAction(key, "resolve_thread", new()
                    {
                        ["thread_id"] = ToolString(thread, "id"), ["resolved"] = !resolved,
                    })));
            }
            column.Add(replies);
        }
        if (!ToolBool(discussion, "complete"))
            column.Add(Text(L("pull_requests.conversation.capped_unknown")));
        column.Add(PrCommentComposer(key));
        return column.Padding(Design.Compact ? 16 : 8, 0);
    }

}
