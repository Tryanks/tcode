using System.Globalization;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private void CopyMarkdownText(string text)
    {
        if (window.Clipboard is { } clipboard) _ = clipboard.SetTextAsync(text);
    }

    private MenuEntry MarkdownItem(string key, Action click) =>
        MenuFlyoutItem(L(key), WindowMenuAnchor.Action(window, click));

    private void MarkdownLinkMenu(Node node, string address, string title)
    {
        string session = SessionId, host = HostId;
        var menu = new List<MenuEntry>();
        if (Uri.TryCreate(address, UriKind.Absolute, out var uri) && WebLink(uri) != null)
        {
            menu.Add(MarkdownItem("markdown.link_open", () => OpenDestination(address)));
            menu.Add(MarkdownItem("markdown.link_copy_address", () => CopyMarkdownText(address)));
            menu.Add(MarkdownItem("markdown.link_copy_text", () => CopyMarkdownText(title)));
            if (!ViewOnly && session.Length > 0 && IsPullLink(uri))
                menu.Add(MarkdownItem("pull_requests.link_to_thread", () =>
                {
                    if (!ViewOnly && session == SessionId && host == HostId)
                        Command("link_pull_request", new() { ["session_id"] = session, ["reference"] = address });
                }));
        }
        else if (ThreadAnchor.Parse(address) != null)
        {
            menu.Add(MarkdownItem("markdown.link_open", () => RunInConversation(() => OpenMessageLink(address))));
            menu.Add(MarkdownItem("markdown.link_copy_address", () => CopyMarkdownText(address)));
        }
        else AddMarkdownPath(menu, address);
        if (menu.Count > 0) node.ContextMenu([.. menu]);
        // A hyperlink is a click target and Fuju's selection area does not take drags that begin on it.
        node.Draggable(e =>
        {
            if (e.Phase == DragPhase.Started) SelectionArea.Of(node)?.Clear();
        }, threshold: 4);
    }

    internal static bool IsPullLink(Uri uri)
    {
        if (uri.Scheme is not ("https" or "http") || uri.UserInfo.Length != 0) return false;
        var path = uri.AbsolutePath.Split('/', StringSplitOptions.RemoveEmptyEntries);
        for (int i = 2; i + 1 < path.Length; i++)
        {
            if (!ulong.TryParse(path[i + 1], NumberStyles.None, CultureInfo.InvariantCulture, out var id) || id == 0) continue;
            if (path[i] is "pull" or "pulls") return true;
            if (path[i] == "merge_requests") return path[i - 1] != "-" || i >= 3;
            if (path[i] == "pull-requests" && uri.Host == "bitbucket.org") return true;
            if (path[i].Equals("pullrequest", StringComparison.OrdinalIgnoreCase) &&
                path[i - 2] == "_git" && (uri.Host == "dev.azure.com" || uri.Host.EndsWith(".visualstudio.com", StringComparison.OrdinalIgnoreCase)))
                return true;
        }
        return false;
    }

    private MenuEntry[] MarkdownImageMenu(Action show, string address)
    {
        var menu = new List<MenuEntry> { MarkdownItem("markdown.open_image", show) };
        if (Uri.TryCreate(address, UriKind.Absolute, out var uri) && uri.Scheme is "http" or "https" or "data")
            menu.Add(MarkdownItem("markdown.image_copy_address", () => CopyMarkdownText(address)));
        else AddMarkdownPath(menu, address);
        return [.. menu];
    }

    private void AddMarkdownPath(List<MenuEntry> menu, string address)
    {
        var cwd = EditorDirectory ?? "";
        if (MarkdownFile.Parse(address)?.Resolve(cwd, MarkdownHome, IsLocalHost) is not { } path) return;
        if (menu.Count > 0) menu.Add(MenuFlyoutSeparator());
        menu.Add(MarkdownItem("chat.open", () => RunInConversation(() => OpenMessageLink(path))));
        if (CanOpenEditor)
            menu.Add(MarkdownItem(IsLocalHost ? "chat.open_zed" : "chat.open_zed_remote", () => RunInConversation(() => OpenEditor(path))));
        if (IsLocalHost && Path.GetDirectoryName(path) is { Length: > 0 } folder)
            menu.Add(MarkdownItem("chat.reveal_in_file_manager", () => RevealProject(folder)));
        menu.Add(MarkdownItem("chat.copy_path", () => CopyMarkdownText(path)));
        string prefix = cwd.Replace('\\', '/').TrimEnd('/') + "/";
        string normalized = path.Replace('\\', '/');
        if (cwd.Length > 0 && normalized.StartsWith(prefix, StringComparison.Ordinal))
            menu.Add(MarkdownItem("markdown.path_copy_relative", () => CopyMarkdownText(normalized[prefix.Length..])));
    }
}
