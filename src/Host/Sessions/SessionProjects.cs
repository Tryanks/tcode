using System.Globalization;
using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private readonly string scratchRoot;

    public static string ScratchRoot => HostFiles.ScratchRoot;

    public SessionModule(string? scratchRoot = null) => this.scratchRoot = scratchRoot ?? ScratchRoot;

    private void RegisterProjects()
    {
        host.Command("create_project", async call =>
        {
            var root = Resolve(call.Args.Required("root"));
            return Wire.Tag("project_id", await OpenProject(root, false, call.Cancel));
        });
        host.Command("create_new_project", async call =>
        {
            var parent = (string?)call.Args["parent"] ?? (string?)host.Settings["new_project_dir"] ?? "~/TcodeProjects";
            string name = call.Args.Required("name").Trim();
            if (name is "." or ".." || name.IndexOfAny(['/', '\\']) >= 0 || name.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0)
                throw InvalidRoot("The project name must be one directory name.");
            return Wire.Tag("project_id", await OpenProject(Path.Combine(Resolve(parent), name), true, call.Cancel));
        });
        host.Command("cycle_project_sort", _ =>
        {
            host.Settings["project_sort"] = (string?)host.Settings["project_sort"] == "name_asc" ? "recent_activity" : "name_asc";
            host.NotifySettingsChanged();
            return Wire.Unit();
        });
        host.Command("toggle_project_collapsed", call =>
        {
            string id = call.Args.Required("project_id");
            _ = Project(id);
            var collapsed = ArrayAt(host.Settings, "collapsed_projects");
            if (collapsed.FirstOrDefault(item => (string?)item == id) is { } current) collapsed.Remove(current);
            else collapsed.Add(id);
            host.NotifySettingsChanged();
            return Wire.Unit();
        });
        host.Command("set_project_icon", SetIcon);
        host.Command("set_project_root", ChangeRoot);
        host.Command("move_session", MoveSession);
        host.Command("start_draft", async call =>
        {
            string project = call.Args.Required("project_id");
            var cwd = await ProjectDirectory(project, (string?)call.Args["cwd"], call.Cancel);
            return Wire.Tag("session_id", Draft(project, cwd, call.Peer).Id);
        });
        host.Command("start_scratch_draft", async call =>
            Wire.Tag("session_id", (await Scratch(call.Peer, call.Cancel)).Id));
        host.Command("set_draft_workspace", call =>
        {
            var r = RequireDraft(call);
            if (r.Preparing || r.State.Meta["worktree"] != null)
                throw new ProtocolException("worktree_busy", "This draft already has a worktree in progress.");
            var workspace = call.Args["mode"]?.AsObject() ?? throw new ProtocolException("decode_error", "A workspace mode is required.");
            switch (workspace.Required("kind"))
            {
                case "new_worktree": _ = workspace.Required("base"); break;
                case "local_checkout": break;
                default: throw new ProtocolException("decode_error", "Unknown workspace mode.");
            }
            r.Extras["workspace"] = workspace.DeepClone();
            r.Status["draft_workspace"] = workspace.DeepClone();
            Signal(r);
            return Wire.Unit();
        });
        host.Command("set_draft_text", call =>
        {
            var r = RequireDraft(call);
            string text = (string?)call.Args["text"] ?? throw new ProtocolException("decode_error", "A draft needs text.");
            if (string.IsNullOrWhiteSpace(text)) text = "";
            if ((string?)r.Meta["draft_text"] != text)
            {
                r.Meta["draft_text"] = text;
                r.Meta["updated_at"] = Seconds;
                Signal(r);
            }
            return Wire.Unit();
        });
        host.Command("restore_draft", call =>
        {
            var state = deletedDrafts.FirstOrDefault(s => s.Id == call.SessionId);
            if (state == null || state.ProjectId == null || !host.Projects.ContainsKey(state.ProjectId))
                throw new ProtocolException("unknown_draft", "This draft can no longer be restored.");
            if (!call.Peer.AllowsProject(state.ProjectId) || call.Peer.SpaceId != null &&
                (string?)state.Extras["draft_device_id"] != call.Peer.DeviceId)
                throw new ProtocolException("out_of_scope", "This draft belongs to a different device.");
            host.Sessions.Add(state.Id, state);
            deletedDrafts.Remove(state);
            Restore(state);
            return Wire.Unit();
        });
        host.Command("add_review_comment", call =>
        {
            var r = Writable(call);
            var comment = call.Args["comment"]?.AsObject() ?? throw new ProtocolException("decode_error", "Missing review comment.");
            _ = comment.Required("file");
            _ = comment.Required("text");
            var comments = ArrayAt(r.Extras, "review_comments");
            comments.Add(comment.DeepClone());
            r.Status["review_comment_drafts"] = comments.DeepClone();
            Signal(r);
            return Wire.Unit();
        });
        host.Command("remove_review_comment", call =>
        {
            var r = Writable(call);
            var index = RequiredInt(call.Args, "index");
            var comments = ArrayAt(r.Extras, "review_comments");
            if (index < 0 || index >= comments.Count) throw new ProtocolException("unknown_comment", "The review comment no longer exists.");
            comments.RemoveAt((int)index);
            r.Status["review_comment_drafts"] = comments.DeepClone();
            Signal(r);
            return Wire.Unit();
        });
    }

    private static ProtocolException InvalidRoot(string reason) => new("invalid_project_root", reason);

    private JsonObject Project(string projectId)
        => host.Projects.TryGetValue(projectId, out var project) ? project
            : throw new ProtocolException("unknown_project", "This project is no longer available.");

    private static string Resolve(string path)
    {
        if (path == "~" || path.StartsWith("~/", StringComparison.Ordinal) ||
            OperatingSystem.IsWindows() && path.StartsWith(@"~\", StringComparison.Ordinal))
            path = Path.Join(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), path.Length > 1 ? path[2..] : "");
        if (!Path.IsPathFullyQualified(path)) throw InvalidRoot($"{path} is not an absolute path on this host.");
        return Path.TrimEndingDirectorySeparator(Path.GetFullPath(path));
    }

    private async Task PrepareWorkspace(Resident r, string? branch, CancellationToken cancel)
    {
        if (r.Preparing || r.Retiring != null) throw Busy();
        using var lifetime = CancellationTokenSource.CreateLinkedTokenSource(cancel, host.Stopping);
        r.Preparation = lifetime;
        try
        {
            Signal(r);
            var git = host.Git ?? throw Unavailable("Worktree support is unavailable.");
            r.CreatingWorktree = git.CreateWorktreeAsync(r.State, branch, lifetime.Token);
            await r.CreatingWorktree;
            lifetime.Token.ThrowIfCancellationRequested();
        }
        catch (Exception error) when (!lifetime.IsCancellationRequested &&
            error is ProtocolException or IOException or UnauthorizedAccessException)
        {
            if (r.Draft && r.Queue.Count == 0)
            {
                r.Extras.Remove("workspace");
                r.Status["draft_workspace"] = new JsonObject { ["kind"] = "local_checkout" };
            }
            throw new ProtocolException("worktree_add", error.Message);
        }
        finally
        {
            r.CreatingWorktree = null;
            r.Preparation = null;
            if (Alive(r)) Signal(r);
        }
    }

    private async Task<string> ProjectDirectory(string id, string? requested, CancellationToken cancel)
    {
        if (MovingProject(id)) throw Moving();
        var project = Project(id);
        string root = project.Required("root");
        string selected = string.IsNullOrEmpty(requested) ? root :
            Path.IsPathRooted(requested) ? Resolve(requested) : Path.GetFullPath(requested, root);
        await Task.Run(async () =>
        {
            if (!Directory.Exists(selected)) throw new ProtocolException("invalid_cwd", $"{selected} is not a directory on this host.");
            if (!WorkspaceAccess.Within(WorkspaceAccess.RealPath(root), WorkspaceAccess.RealPath(selected)) &&
                !await GitWorktrees.ContainsDirectoryAsync(new(root, cancel), selected))
                throw new ProtocolException("cwd_outside_project", "Select a directory in this project or its linked worktrees.");
        }, cancel);
        if (!WorkspaceAccess.PathComparer.Equals(Project(id).Required("root"), root) || MovingProject(id))
            throw new ProtocolException("project_busy", "The project's directory changed.");
        return selected;
    }

    private async Task<string> OpenProject(string root, bool create, CancellationToken cancel)
    {
        await Task.Run(() =>
        {
            if (create) Directory.CreateDirectory(root);
            if (!Directory.Exists(root)) throw InvalidRoot($"{root} is not a directory on this host.");
        }, cancel);
        var found = host.Projects.Values.FirstOrDefault(p => WorkspaceAccess.PathComparer.Equals((string?)p["root"], root));
        if (found != null) return found.Required("id");
        string id = Id();
        host.Projects.Add(id, new JsonObject
        {
            ["id"] = id, ["name"] = ProjectName(root), ["root"] = root, ["created_at"] = Seconds,
            ["quick_chat"] = WorkspaceAccess.PathComparer.Equals(scratchRoot, root), ["permission_defaults"] = new JsonObject()
        });
        InvalidateIndex();
        host.Changed();
        return id;
    }

    private static string ProjectName(string path) => Path.GetFileName(path) is { Length: > 0 } name ? name : path;

    private async Task<JsonObject> SetIcon(HostCall call)
    {
        var id = call.Args.Required("project_id");
        var project = Project(id);
        var previous = (string?)project["icon_path"];
        string? path = null;
        if (call.Args["png"] is JsonNode bytes)
        {
            if (bytes is not JsonArray raw || raw.Count > 128 * 1024)
                throw new ProtocolException("invalid_icon", "Expected a PNG of at most 128 KiB.");
            var buffer = raw.Select(b => Int(b) is long n and >= 0 and <= 255 ? (byte)n
                : throw new ProtocolException("invalid_icon", "Invalid image byte.")).ToArray();
            path = Path.Combine(host.DataDirectory, "project-icons", $"{Id()}.png");
            await Task.Run(async () =>
            {
                HostFiles.ValidateIcon(buffer);
                Directory.CreateDirectory(Path.GetDirectoryName(path)!);
                await File.WriteAllBytesAsync(path, buffer, call.Cancel);
            }, call.Cancel);
        }
        if (host.Projects.GetValueOrDefault(id) != project || previous != (string?)project["icon_path"])
        {
            if (path != null) await DeleteIcon(path);
            throw new ProtocolException("project_changed", "This project changed while its icon was being saved.");
        }
        Put(project, "icon_path", path);
        InvalidateIndex();
        host.Changed();
        if (previous != null) await DeleteIcon(previous);
        return Wire.Unit();
    }

    private async Task DeleteIcon(string path)
    {
        var root = Path.Combine(host.DataDirectory, "project-icons");
        if (!WorkspaceAccess.PathComparer.Equals(Path.GetDirectoryName(path), root) ||
            host.Projects.Values.Any(p => (string?)p["icon_path"] == path)) return;
        await Task.Run(() =>
        {
            WorkspaceAccess.RequireUnder(root, path);
            File.Delete(path);
        });
    }

    private async Task<Resident> Scratch(HostPeer peer, CancellationToken cancel)
    {
        if (peer.SpaceId != null) throw new ProtocolException("out_of_scope", "Scratch directories are outside shared projects.");
        var daily = Path.Combine(scratchRoot, DateTime.Today.ToString("yyyy-MM-dd", CultureInfo.InvariantCulture));
        await Task.Run(() => Directory.CreateDirectory(daily), cancel);
        return Draft(await OpenProject(scratchRoot, false, cancel), daily, peer);
    }

    private Resident RequireDraft(HostCall call)
    {
        var r = Writable(call);
        if (!r.Draft) throw new ProtocolException("not_a_draft", "This thread has already started.");
        return r;
    }

    private Resident Draft(string projectId, string cwd, HostPeer peer)
    {
        string? device = peer.SpaceId != null ? peer.DeviceId : null;
        var standing = All().FirstOrDefault(r => r.Draft && !Archived(r) && (string?)r.Meta["draft_text"] == "" &&
            !r.SettleBlocked && r.State.ProjectId == projectId && WorkspaceAccess.PathComparer.Equals(r.State.Cwd, cwd)
            && (string?)r.Extras["draft_device_id"] == device);
        if (standing == null)
        {
            var recent = All().Where(r => !r.Draft && !Archived(r)).OrderByDescending(r => Int(r.Meta["updated_at"])).ToList();
            var local = recent.FirstOrDefault(r => r.State.ProjectId == projectId);
            var defaults = local ?? recent.FirstOrDefault();
            var session = NewSession(projectId, cwd, defaults?.Provider ?? "claude_code");
            var meta = session.Meta;
            meta["draft_text"] = "";
            Put(session.Extras, "draft_device_id", device);
            if (defaults != null)
                foreach (var key in new[] { "profile_id", "model", "acp_agent_id" }) Put(meta, key, defaults.Meta[key]);
            ChooseVisibleProfile(meta, peer);
            SetDefaults(meta, local?.Meta, draft: true);
            SeedCommands(session);
            standing = Install(session);
        }
        else
        {
            var previous = Copy(standing.Meta);
            ChooseVisibleProfile(standing.Meta, peer);
            if ((string?)previous["provider"] != standing.Provider ||
                (string?)previous["profile_id"] != (string?)standing.Meta["profile_id"] ||
                (string?)previous["model"] != (string?)standing.Meta["model"])
            {
                SetDefaults(standing.Meta, previous);
                standing.Options = null;
                standing.Confirmed = null;
                SeedCommands(standing.State);
            }
            standing.Meta.Remove("guide_for");
            standing.Meta["updated_at"] = Seconds;
        }
        if (peer.SpaceId != null) host.Remote?.FitDraft(standing.State, peer);
        SeedAcp(standing);
        host.Git?.Refresh(standing.State);
        Signal(standing);
        return standing;
    }

    private static SessionState NewSession(string projectId, string cwd, string provider)
    {
        var session = new SessionState(Id());
        var m = session.Meta;
        m["provider"] = provider;
        m["title"] = $"New {ProviderLabel(provider)} session";
        m["cwd"] = cwd;
        m["project_id"] = projectId;
        m["model"] = null;
        m["option_selections"] = new JsonArray();
        m["pull_requests"] = new JsonArray();
        m["resume_cursor"] = null;
        m["created_at"] = Seconds;
        m["updated_at"] = Seconds;
        return session;
    }

    private Resident Install(SessionState session)
    {
        host.Sessions.Add(session.Id, session);
        Restore(session);
        return sessions[session.Id];
    }

    private void CommitDraft(Resident r)
    {
        if (!r.Draft) return;
        r.Meta.Remove("draft_text");
        r.Extras.Remove("draft_device_id");
        r.Meta["updated_at"] = Seconds;
        host.Publish("session_events", Wire.Tag("session_snapshot", new JsonObject
        {
            ["from"] = 0, ["end"] = 0, ["total"] = 0, ["total_turns"] = 0,
            ["records"] = new JsonArray(), ["truncated"] = false
        }), c => c.SessionId == r.Id);
        host.Changed();
    }

    public async Task MoveAgentThreadAsync(SessionState target, HostPeer peer, string projectId, string cwd,
        bool ownTurn, CancellationToken cancel)
    {
        if (Thread(target.Id).State != target || !peer.AllowsProject(projectId))
            throw Refused("This project or thread is outside the current space.");
        await MoveSession(new HostCall(peer, "move_session", new()
        {
            ["session_id"] = target.Id, ["project_id"] = projectId, ["cwd"] = cwd
        }, cancel), ownTurn);
    }

    private Task<JsonObject> MoveSession(HostCall call) => MoveSession(call, false);

    private async Task<JsonObject> MoveSession(HostCall call, bool ownTurn)
    {
        var r = Writable(call);
        string projectId = call.Args.Required("project_id");
        var cwd = await ProjectDirectory(projectId, (string?)call.Args["cwd"], call.Cancel);
        if (r.Draft) throw new ProtocolException("draft_session", "Start the draft in the other project.");
        if (r.Meta["worktree"] != null)
            throw new ProtocolException("worktree_session", "This thread runs in its own worktree.");
        if (!Alive(r) || Writable(call) != r) throw Busy();
        if (r.State.ProjectId == projectId && r.State.Cwd == cwd) return Wire.Unit();
        if (!ownTurn && r.Busy) throw Busy();
        bool native = Flag(Caps(r.Provider)["session_move"]) && r.Meta["resume_cursor"] != null && r.Meta["moved_from"] == null;
        if (!native && !ownTurn) await StopAsync(r.State, call.Cancel);
        r.Meta["project_id"] = projectId;
        RebaseThread(r, cwd);
        host.Git?.Refresh(r.State);
        Signal(r);
        return Wire.Unit();
    }

    private void RebaseThread(Resident r, string cwd)
    {
        string from = r.State.Cwd;
        r.Meta["cwd"] = cwd;
        r.Meta["updated_at"] = Seconds;
        r.Status["git_branch"] = null;
        r.Status["branches"] = new JsonArray();
        if (r.Draft || from == cwd) return;
        if (Flag(Caps(r.Provider)["session_move"]) && r.Meta["resume_cursor"] != null && r.Meta["moved_from"] == null)
        {
            host.Append(r.State, new(AgentKind.SessionMoved, new() { ["from"] = from, ["to"] = cwd }));
        }
        else
        {
            r.Meta["moved_from"] ??= from;
            r.Meta["resume_cursor"] = null;
            r.Meta.Remove("pending_fork");
        }
    }

    private async Task<JsonObject> ChangeRoot(HostCall call)
    {
        string id = call.Args.Required("project_id");
        var project = Project(id);
        string root = Resolve(call.Args.Required("root"));
        string old = project.Required("root");
        bool move = Flag(call.Args["move_files"]);
        if (!move && WorkspaceAccess.PathComparer.Equals(root, old)) return Wire.Unit();
        if (move && (WorkspaceAccess.Within(old, root) ||
            WorkspaceAccess.Within(WorkspaceAccess.RealPath(old), WorkspaceAccess.RealPath(root))))
            throw InvalidRoot("A project cannot be moved inside itself.");
        if (!movingProjects.Add(id)) throw new ProtocolException("project_busy", "A move is already in progress.");
        try
        {
            var affected = All().Where(r => r.State.ProjectId == id || WorkspaceAccess.Within(old, r.State.Cwd)).ToList();
            if (affected.Any(r => r.HasWork || r.TaskCount > 0 || r.Queue.Count > 0 && (r.Draft || r.Process != null)))
                throw new ProtocolException("project_busy", "A thread of this project is still running.");
            foreach (var r in affected) await StopAsync(r.State, call.Cancel);
            var copied = await Task.Run(() =>
            {
                if (move) return MoveTree(old, root, call.Cancel);
                if (!Directory.Exists(root)) throw InvalidRoot($"{root} is not a directory on this host.");
                return null;
            }, call.Cancel);
            var target = host.Projects.Values.FirstOrDefault(p => WorkspaceAccess.PathComparer.Equals((string?)p["root"], root));
            var paths = new List<string>();
            foreach (var r in affected)
            {
                if (target != null && r.State.ProjectId == id) r.Meta["project_id"] = target.Required("id");
                if (WorkspaceAccess.Within(old, r.State.Cwd))
                    RebaseThread(r, Rebase(r.State.Cwd));
                foreach (var worktree in Rows(r.Meta["other_worktrees"]).Prepend(r.Meta["worktree"] as JsonObject).OfType<JsonObject>())
                {
                    string workRoot = worktree.Required("root_project_path");
                    if (WorkspaceAccess.Within(old, workRoot)) worktree["root_project_path"] = Rebase(workRoot);
                    if ((string?)worktree["path"] is { } path && WorkspaceAccess.Within(old, path)) worktree["path"] = Rebase(path);
                    paths.Add((string?)worktree["path"] ?? r.State.Cwd);
                }
            }
            if (target == null)
            {
                if ((string?)project["name"] == ProjectName(old)) project["name"] = ProjectName(root);
                project["root"] = root;
                project["quick_chat"] = WorkspaceAccess.PathComparer.Equals(root, scratchRoot);
            }
            else
            {
                var permissions = ObjectAt(target, "permission_defaults");
                foreach (var (key, value) in ObjectAt(project, "permission_defaults"))
                    permissions[key] ??= value?.DeepClone();
                target["icon_path"] ??= project["icon_path"]?.DeepClone();
                host.Projects.Remove(id);
                ForgetProjectPreferences(id);
            }
            host.Changed();
            if (copied != null)
            {
                await host.FlushAsync(host.Stopping);
                try { await Task.Run(copied.RemoveOriginals, host.Stopping); }
                catch (Exception error) when (error is IOException or UnauthorizedAccessException)
                {
                    host.Notify("error", Wire.Tag("move_left_behind", new JsonObject { ["error"] = error.Message }));
                }
            }
            if (host.Git != null && paths.Count > 0)
            {
                try { await host.Git.RepairWorktreesAsync(root, paths, host.Stopping); }
                catch (Exception ex) { host.Notify("error", Wire.Tag("external", ex.Message)); }
            }
            movingProjects.Remove(id);
            foreach (var r in affected)
            {
                r.StartFailed = false;
                host.Git?.Refresh(r.State);
                Signal(r);
                if (r.Queue.Count > 0) Wake(r);
            }
            InvalidateIndex();
            return Wire.Unit();

            string Rebase(string path) => Path.GetFullPath(Path.Combine(root, Path.GetRelativePath(old, path)));
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            throw new ProtocolException("move_project_failed", e.Message);
        }
        finally { movingProjects.Remove(id); }
    }

    private static ProjectCopy? MoveTree(string from, string to, CancellationToken cancel)
    {
        if (Path.Exists(to)) throw InvalidRoot($"{to} already exists.");
        for (int attempt = 0; ; attempt++)
        {
            cancel.ThrowIfCancellationRequested();
            try { Directory.Move(from, to); return null; }
            catch (IOException e) when ((e.HResult & 65535) == (OperatingSystem.IsWindows() ? 17 : 18))
            {
                return ProjectCopy.Publish(from, to, cancel);
            }
            catch (Exception e) when (OperatingSystem.IsWindows() && attempt < 6 &&
                e is IOException or UnauthorizedAccessException && (e.HResult & 65535) is 5 or 32 &&
                Directory.Exists(from) && !Path.Exists(to))
            {
                // A short-lived Git status process can still hold the directory as its CWD.
                if (cancel.WaitHandle.WaitOne(20 << attempt)) cancel.ThrowIfCancellationRequested();
            }
        }
    }

    private void ForgetProjectPreferences(string id)
    {
        var collapsed = ArrayAt(host.Settings, "collapsed_projects");
        if (collapsed.FirstOrDefault(item => (string?)item == id) is { } current) collapsed.Remove(current);
        if ((string?)host.Settings["last_project_id"] == id) host.Settings.Remove("last_project_id");
        (host.Settings["project_settlement_overrides"] as JsonObject)?.Remove(id);
        (host.Settings["project_merge_methods"] as JsonObject)?.Remove(id);
        host.NotifySettingsChanged();
    }
}
