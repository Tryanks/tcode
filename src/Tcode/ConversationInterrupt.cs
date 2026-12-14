using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

internal sealed class ReturnedInput
{
    internal string Text { get; private set; } = "";
    internal List<MessageFile> Files { get; } = [];
    internal List<MemoryAttachment> Uploads { get; } = [];
    internal List<(string Name, string Error)> Errors { get; } = [];

    internal static ReturnedInput Read(JsonArray messages)
    {
        var returned = new ReturnedInput();
        var text = new List<string>();
        foreach (var message in messages.OfType<JsonObject>())
        {
            if (message["text"] is JsonValue value && value.TryGetValue<string>(out var part) &&
                !string.IsNullOrWhiteSpace(part)) text.Add(part);
            if (message["attachments"] is not JsonArray files) continue;
            foreach (var file in files.OfType<JsonObject>()) returned.Add(file);
        }
        returned.Text = string.Join("\n\n", text);
        return returned;
    }

    private void Add(JsonObject file)
    {
        var path = file["source_path"]?.ToString() ?? "";
        var mime = file["media_type"]?.ToString() ?? "";
        var name = path[(Math.Max(path.LastIndexOf('/'), path.LastIndexOf('\\')) + 1)..];
        var imageExtension = mime switch
        {
            "image/png" => ".png", "image/jpeg" => ".jpg", "image/gif" => ".gif", "image/webp" => ".webp",
            "image/tiff" => ".tiff", "image/bmp" => ".bmp", _ => null
        };
        if (path.Length > 0 && imageExtension == null)
        {
            if (!Files.Any(f => f.Path == path)) Files.Add(new(name, path, true, false));
            return;
        }
        if (name.Length == 0)
            name = "attachment" + (imageExtension ?? (mime == "application/pdf" ? ".pdf" : mime.StartsWith("text/", StringComparison.Ordinal) ? ".txt" : ".bin"));
        else if (imageExtension != null && !AttachmentImage.Matches(name)) name += imageExtension;
        try
        {
            var data = Convert.FromBase64String(file["data_base64"]?.ToString() ?? "");
            Uploads.Add(new(name, data));
        }
        catch (FormatException error) { Errors.Add((name, error.Message)); }
    }
}

internal sealed class StopDeadline(string task, ulong since, long observed)
{
    internal string TaskId { get; } = task;
    internal ulong Since { get; } = since;
    internal int Remaining(long now) => (int)Math.Clamp(15000 - (now - observed), 0, 15000);
    internal readonly Signal<bool> Due = new(false);
}

internal sealed class PendingStops
{
    private readonly Dictionary<string, StopDeadline> seen = [];

    internal StopDeadline? Find(string task = "") => seen.GetValueOrDefault(task);

    internal IReadOnlyList<StopDeadline> Observe(JsonNode? status, long now)
    {
        if (seen.Count == 0 && status?["stopping_since"] == null &&
            status?["background_tasks"] is not JsonArray { Count: > 0 }) return [];
        var active = new Dictionary<string, ulong>();
        if ((bool?)status?["stopping"] == true && ulong.TryParse(status["stopping_since"]?.ToString(), out var stamp))
            active[""] = stamp;
        if (status?["background_tasks"] is JsonArray tasks)
            foreach (var row in tasks.OfType<JsonObject>())
                if ((bool?)row["ended"] != true && row["task"]?["id"]?.ToString() is { Length: > 0 } task &&
                    ulong.TryParse(row["stopping_since"]?.ToString(), out var since)) active[task] = since;

        foreach (var (task, stop) in seen)
            if (!active.TryGetValue(task, out var since) || since != stop.Since) seen.Remove(task);
        var added = new List<StopDeadline>();
        foreach (var (task, since) in active)
            if (!seen.ContainsKey(task)) added.Add(seen[task] = new(task, since, now));
        return added;
    }
}

public sealed partial class Workspace
{
    private async Task InterruptTurn(string host, string id, MessageDraft draft)
    {
        if (host != HostId || id != SessionId || ViewOnly || draft.Interrupting.Value || Flag(SessionStatus, "stopping")) return;
        draft.Interrupting.Value = true;
        var owner = paneOwner ?? this;
        var response = await owner.SendCommand("interrupt", SessionFields(id)).ConfigureAwait(false);
        var returned = Field(response, "type") == "unsent" && response?["content"] is JsonArray { Count: > 0 } messages
            ? await Task.Run(() => ReturnedInput.Read(messages)).ConfigureAwait(false) : null;
        window.Post(() =>
        {
            draft.Interrupting.Value = false;
            if (returned == null || owner.Unmounted.IsCancellationRequested ||
                !messageDrafts.TryGetValue((host, id), out var current) || !ReferenceEquals(current, draft)) return;
            if (returned.Text.Length > 0)
            {
                var text = draft.Append(returned.Text);
                if (owner.HostId == host) owner.UpdateMessageText(id, draft, text);
                else draft.Edit(text);
            }
            foreach (var file in returned.Files)
                if (!draft.Files.Any(item => item.Path == file.Path)) draft.Files.Add(file);
            foreach (var file in returned.Uploads) owner.Attach(host, id, draft, file);
            if (returned.Errors.Count > 0)
                owner.Error = string.Join("\n", returned.Errors.Select(error => L("attach.read_failed")
                    .Replace("%{name}", error.Name).Replace("%{error}", error.Error)));
            draft.Changes.Value++;
            if (id == SessionId && host == HostId && !Design.Compact && draft.Editor is { IsMounted: true } editor)
                editor.Focus();
        });
    }

    private void TrackStops()
    {
        if (SessionId.Length == 0) return;
        if (!messageDrafts.TryGetValue((HostId, SessionId), out var draft))
        {
            if (!Flag(SessionStatus, "stopping") && !Elements(SessionStatus?["background_tasks"]).Any(t => t["stopping_since"] != null)) return;
            draft = CurrentMessageDraft();
        }
        foreach (var stop in draft.Stops.Observe(SessionStatus, Environment.TickCount64))
            _ = WakeUnanswered(draft.Stops, stop, (paneOwner ?? this).Unmounted);
    }

    private async Task WakeUnanswered(PendingStops stops, StopDeadline stop, CancellationToken cancel)
    {
        try
        {
            while (stop.Remaining(Environment.TickCount64) is > 0 and var milliseconds)
                await Task.Delay(milliseconds, cancel).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested) { return; }
        window.Post(() =>
        {
            if (!cancel.IsCancellationRequested && stops.Find(stop.TaskId) == stop) stop.Due.Value = true;
        });
    }

    private string HarnessName(JsonNode? status)
    {
        var agent = Field(status, "acp_agent_id");
        if (Field(Settings?["acp_agents"]?[agent], "name") is { Length: > 0 } acp) return acp;
        var provider = Field(status, "provider");
        var profile = Field(status, "requested_profile_id");
        if (profile.Length == 0) profile = Field(status, "profile_id");
        if (profile.Length == 0) profile = BuiltinProfile(provider);
        if (Field(Settings?["profiles"]?[profile], "display_name") is { Length: > 0 } display) return display;
        return provider.Length == 0 ? L("providers.harness.unnamed") : ProviderTitle(provider);
    }

    private Node ForceTermination(StopDeadline stop)
    {
        var host = HostId;
        var session = SessionId;
        var harness = HarnessName(SessionStatus);
        string Label(string key) => L(key).Replace("%{harness}", harness);
        bool Allowed() => !ViewOnly && HostId == host && SessionId == session &&
            messageDrafts.TryGetValue((host, session), out var draft) && draft.Stops.Find(stop.TaskId) == stop && stop.Due.Value;
        async Task Confirm()
        {
            if (!Allowed()) return;
            if (await Dialog.Show(Label("composer.force_terminate_title"), Label("composer.force_terminate_description"),
                L("composer.force_terminate"), close: L("composer.force_terminate_cancel")) == ContentDialogResult.Primary && Allowed())
                Command("force_terminate", SessionFields(session));
        }
        var background = stop.TaskId.Length > 0;
        var button = Button(L(background ? "background.force_terminate" : "composer.force_terminate"), () => _ = Confirm())
            .Foreground(Design.Negative).Enabled(Allowed).TestId(background ? "background-force-terminate" : "force-terminate");
        if (background) return button.ToolTip(Label("background.unanswered_detail"));
        return Row(Text(Label("composer.stop_unanswered")).FontSize(13).Wrap().Grow(), button)
            .AlignItems(Align.Center).Gap(6);
    }
}
