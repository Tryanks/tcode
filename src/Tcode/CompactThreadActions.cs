using System.Text.Json.Nodes;

namespace Tcode;

public sealed partial class Workspace
{
    private List<ThreadAction> ThreadContextActions(string id, JsonNode meta, string title)
    {
        List<ThreadAction> actions = [];
        void Add(string key, Action execute, bool enabled = true, bool? check = null, bool danger = false) =>
            actions.Add(new ThreadAction(L(key), execute, enabled, check, danger, key));
        void Separate() => actions.Add(new ThreadAction(""));
        void Delete() => Add("sidebar.ctx_delete", () => _ = DeleteThread(meta), danger: true);
        void Copy(string value)
        {
            if (window.Clipboard is { } clipboard) _ = clipboard.SetTextAsync(value);
        }
        void CopyAndExport()
        {
            Add("sidebar.ctx_copy_path", () => Copy((string?)meta["cwd"] ?? ""));
            Add("sidebar.ctx_copy_id", () => Copy(id));
            Separate();
            Add("sidebar.ctx_export_jsonl", () => _ = ExportThread(id, "jsonl"));
            Add("sidebar.ctx_export_markdown", () => _ = ExportThread(id, "markdown"));
        }
        bool full = !ViewOnly && (string?)Scope?["type"] == "full";
        bool draft = meta["draft_text"] != null;
        if (!Design.Compact)
        {
            Add("panes.open_beside", () => OpenBeside(id),
                PaneList.Any(pane => pane.Thread.SessionId == id) || CanSplitPane(ActivePane, false));
            if (!draft) Separate();
        }
        if (draft)
        {
            if (full) Delete();
            return actions;
        }
        if (ViewOnly)
        {
            CopyAndExport();
            return actions;
        }

        var activity = Common.Activity?[id] ?? threadBrowserActivity.GetValueOrDefault(id);
        Add("sidebar.ctx_rename", () => BeginSidebarRename(id, title));
        bool generating = (paneOwner ?? this).generatingTitles.Contains(id);
        Add(generating ? "sidebar.ctx_stop_title" : "sidebar.ctx_regenerate_title",
            () => Command(generating ? "cancel_title_generation" : "regenerate_session_title", SessionFields(id)));
        if (activity?["fork"] is JsonNode fork && fork.ToString() != "unsupported")
            Add("sidebar.ctx_fork", () => _ = SelectResult(SendCommand("fork_thread", new() { ["id"] = id })));
        if (meta["worktree"] != null)
            Add("sidebar.ctx_merge_worktree", () => Command("merge_worktree", SessionFields(id)));
        else Add("sidebar.ctx_move_thread", () => _ = MoveThread(meta));
        Add("pull_requests.link_menu", () => _ = PromptPullRequest(id));
        Add("sidebar.ctx_mark_unread", () =>
        {
            if (full) Command("mark_session_unread", SessionFields(id));
            else
            {
                string scope = (string?)Scope?["content"]?["space_id"] ?? "full";
                readThrough[id] = 0;
                DevicePreferences.Save(JsonValue.Create(0L), "navigation", "read_receipts", HostId.Length == 0 ? "local" : HostId, scope, id);
                IndexRevision++;
            }
        });

        Separate();
        bool settled = IsRowSettled(meta);
        bool pinned = !settled && meta["pinned_at"] != null;
        Add(pinned ? "sidebar.ctx_unpin" : "sidebar.ctx_pin", () => Command(pinned ? "unpin_session" : "pin_session", SessionFields(id)));
        Add(settled ? "sidebar.ctx_unsettle" : "sidebar.ctx_settle",
            () => Command(settled ? "unsettle_session" : "settle_session", SessionFields(id)),
            settled || (bool?)activity?["settle_blocked"] != true);
        if (full && pinned && !GroupedSidebar)
        {
            string? project = OptionalValue(ProjectFilter);
            var rows = OrderedPinned(Common.Sessions.Values.Where(row => InThreadRoster(row) && !IsRowSettled(row) &&
                (project == null || (string?)row["project_id"] == project))).Select(row => (string)row["id"]!).ToList();
            int index = rows.IndexOf(id);
            if (index >= 0)
            {
                Add("sidebar.ctx_move_up", () => PlaceArrangedThread(id, ArrangeSection.Pinned, rows[index - 1], false, project), index > 0);
                Add("sidebar.ctx_move_down", () => PlaceArrangedThread(id, ArrangeSection.Pinned, rows[index + 1], true, project), index + 1 < rows.Count);
            }
        }
        if (Design.Compact) Add("sidebar.ctx_arrange", () => (paneOwner ?? this).OpenArrangeThreads(id));

        Separate();
        bool follow = meta["follow_up"] != null, parked = meta["parked_at"] != null;
        Add(follow ? "control.follow_up.remove" : "control.follow_up.add",
            () => Command("set_follow_up", new() { ["session_id"] = id, ["on"] = !follow }));
        Add(parked ? "control.follow_up.unpark" : "control.follow_up.park",
            () => Command("set_parked", new() { ["session_id"] = id, ["parked"] = !parked }));
        if ((int?)activity?["wakes"]?["notify"] > 0)
        {
            var watched = Entries(meta["control_watches"]).SelectMany(watch => Entries(watch["thread_ids"]))
                .Select(node => node.ToString()).Distinct().Select(value => (JsonNode?)JsonValue.Create(value)).ToArray();
            Add("sidebar.ctx_stop_watches", () => Command("stop_watching_threads", new() { ["session_id"] = id, ["thread_ids"] = new JsonArray(watched) }));
        }

        Separate();
        actions.Add(new ThreadAction(L("sidebar.ctx_auto_settle")));
        bool auto = meta["auto_settle_disabled_at"] == null;
        void AutoSettle(bool enabled) => Command("set_auto_settle", new() { ["session_id"] = id, ["enabled"] = enabled });
        Add("sidebar.ctx_auto_settle_enabled", () => AutoSettle(true), check: auto);
        Add("sidebar.ctx_auto_settle_disabled", () => AutoSettle(false), check: !auto);
        Separate();
        CopyAndExport();
        Separate();
        Add("sidebar.archive", () => _ = ArchiveThread(meta), (bool?)activity?["working"] != true);
        if (full) Delete();
        if (full && CanManageHosting && (string?)meta["project_id"] is { } projectId && Common.Projects.TryGetValue(projectId, out var parent))
        {
            Separate();
            actions.Add(new ThreadAction(L("spaces.share.project").Replace("%{name}", (string?)parent["name"]), () => { }, false));
            foreach (var space in Entries(Hosting?["spaces"]))
            {
                string spaceId = (string)space["id"]!;
                actions.Add(new ThreadAction(L("spaces.share.to").Replace("%{name}", (string?)space["name"]),
                    () => ToggleProjectShare(spaceId, projectId), Checked: Entries(space["project_ids"]).Any(node => node.ToString() == projectId), Key: "share/" + spaceId));
            }
            Add("spaces.share.new", () => _ = ShareInNewSpace(projectId));
        }
        return actions;
    }
}
