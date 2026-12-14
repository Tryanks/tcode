using Fuju;
using Fuju.Platform;

namespace Tcode;

public sealed partial class Workspace
{
    private readonly Dictionary<string, Replica> compactLeads = new(StringComparer.Ordinal);

    private (ThreadAnchor Target, string Title)? LeadLink()
    {
        if (Field(SessionMeta, "parent_session_id") is { Length: > 0 } lead && lead != SessionId)
            return (new(lead, null, null), (string?)ThreadMeta(lead)?["title"] ?? L("mobile.thread"));
        var remote = SessionMeta?["remote_parent"];
        if (Field(remote, "machine") is { Length: > 0 } machine && Field(remote, "thread_id") is { Length: > 0 } id &&
            !OperatingSystem.IsBrowser() && (paneOwner ?? this).ActivateRemoteThread != null)
            return (new(id, machine, null), (string?)remote?["title"] ?? GroupMachineTitle(machine));
        return null;
    }

    private void FollowLead()
    {
        if (LeadLink() is { } link) RunInConversation(() => OpenThreadAnchor(link.Target));
        else (paneOwner ?? this).Page = "threads";
    }

    private void CompactAncestors()
    {
        _ = (paneOwner ?? this).IndexRevision;
        string id = SessionId;
        bool keep = Design.CompactFor(window) && MainPage is "chat" or "tools" && id.Length > 0;
        var wanted = new HashSet<string>(StringComparer.Ordinal);
        if (keep)
        {
            string parent = Field(SessionMeta, "parent_session_id");
            while (parent.Length > 0 && parent != id && wanted.Add(parent))
            {
                if (!compactLeads.ContainsKey(parent))
                {
                    var lead = new Replica();
                    lead.Select(parent);
                    compactLeads.Add(parent, lead);
                    foreach (var topic in ThreadTopics)
                        if (topic != "git_status") Subscribe(topic, SessionFields(parent));
                }
                parent = Field(ThreadMeta(parent), "parent_session_id");
            }
        }
        foreach (string previous in compactLeads.Keys.Where(key => !wanted.Contains(key)).ToArray())
        {
            compactLeads.Remove(previous);
            if (previous == id) continue;
            foreach (var topic in ThreadTopics)
                if (topic != "git_status") Unsubscribe(topic, SessionFields(previous));
        }
    }

    private void SwitchThread(string id)
    {
        if (SessionId.Length > 0)
        {
            bool retain = Design.CompactFor(window) && id.Length > 0 && Field(ThreadMeta(id), "parent_session_id") == SessionId;
            if (retain)
            {
                var previous = new Replica();
                previous.CopyThreadFrom(replica);
                compactLeads[SessionId] = previous;
            }
            foreach (var topic in ThreadTopics)
                if (!retain || topic == "git_status") Unsubscribe(topic, SessionFields(SessionId));
        }
        ResetTools();
        waitingForCapabilities = null;
        if (compactLeads.Remove(id, out var lead)) replica.CopyThreadFrom(lead);
        else replica.Select(id);
    }

    private Node CompactBackGesture(Node pane)
    {
        PointerEvent? start = null;
        return pane.OnPointerPressed(e =>
        {
            start = Design.CompactFor(window) && e.PointerType == PointerType.Touch && e.WindowPosition.X <= 24
                ? e.Event : null;
        }).OnPointerMoved(e =>
        {
            if (start is not { } down || down.PointerId != e.Event.PointerId) return;
            var movement = e.WindowPosition;
            if (Math.Abs(movement.Y - down.Position.Y) > Math.Abs(movement.X - down.Position.X) + 10) start = null;
        }).OnPointerReleased(e =>
        {
            if (start is not { } down || e.Event.PointerId != down.PointerId) return;
            start = null;
            float dx = e.WindowPosition.X - down.Position.X, dy = e.WindowPosition.Y - down.Position.Y;
            if (dx < Math.Min(window.Size.Width * .22f, 96) || dx < Math.Abs(dy) * 2) return;
            string id = SessionId, page = Page;
            window.Post(() =>
            {
                if (!pane.IsMounted || SessionId != id || Page != page || !Design.CompactFor(window)) return;
                if (page == "tools") SetToolScreen("chat");
                else if (page == "chat") FollowLead();
            });
        });
    }
}
