using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private bool restoredToolMode;

    private void SelectTool(ToolPage page)
    {
        SelectedTool = (int)page;
        string name = page switch
        {
            ToolPage.Changes => "diff",
            ToolPage.PullRequests => "pull_requests",
            ToolPage.Preview => "preview",
            _ => "terminal",
        };
        DevicePreferences.Save(name, "navigation", "panel");
    }

    private Node ToolDock()
    {
        if (!restoredToolMode)
        {
            restoredToolMode = true;
            SelectedTool = DevicePreferences.Read("navigation", "panel")?.ToString() switch
            {
                "diff" => (int)ToolPage.Changes,
                "pull_requests" => (int)ToolPage.PullRequests,
                "preview" => (int)ToolPage.Preview,
                _ => SelectedTool,
            };
        }
        return new ConversationTools(this).AlignSelf(Align.Stretch).Grow();
    }

    private sealed class ConversationTools(Workspace owner) : Component
    {
        // Original default panel width. SplitPanel clamps both panes to their minimums.
        private readonly Signal<float> rightWidth = new((int?)DevicePreferences.Read("right_panel_width") ?? 560);
        private readonly Signal<float> terminalHeight = new(0);
        private readonly Signal<Size> extent = new(default);
        private readonly Signal<bool> wide = new(false);
        private Size measured;
        private bool scheduled;
        private int pendingResize;

        protected override Node Build()
        {
            var window = AppWindow.Current;
            return Show(() => wide.Value && window.Size.Width >= 900,
                () => Show(() => owner.SelectedTool == (int)ToolPage.Terminal,
                    () => Split(true), () => Split(false)).Grow(),
                () => owner.ToolsView()).Grow();
        }

        private Node Split(bool terminal)
        {
            float SavedHeight()
            {
                if (terminalHeight.Value > 0) return terminalHeight.Value;
                _ = owner.Revision;
                return (float?)owner.SessionStatus?["terminal_height"] is > 0 and var height ? height : 245;
            }
            float Position() => terminal
                ? extent.Value.Height - 1 - SavedHeight()
                : extent.Value.Width - 1 - rightWidth.Value;
            void Moved(float position)
            {
                if (terminal) terminalHeight.Value = Math.Max(0, extent.Value.Height - 1 - position);
                else rightWidth.Value = Math.Max(0, extent.Value.Width - 1 - position);
                _ = SaveSize(terminal, ++pendingResize, owner.SessionId);
            }
            return SplitPanel(owner.Conversation(), owner.ToolsView(), terminal ? Orientation.Vertical : Orientation.Horizontal,
                terminal ? 160 : 320, terminal ? 130 : 320, Position, Moved)
                .TestId(terminal ? "conversation-terminal-dock" : "conversation-side-dock").Grow();
        }

        private async Task SaveSize(bool terminal, int change, string session)
        {
            // A drag can produce many moves before the user releases the divider.
            try { await Task.Delay(140, Unmounted); }
            catch (OperationCanceledException) { return; }
            if (pendingResize != change || session != owner.SessionId) return;
            if (!terminal) DevicePreferences.Save((int)Math.Round(rightWidth.Value), "right_panel_width");
            else if (!owner.ViewOnly && session.Length > 0)
                owner.Command("set_terminal_height", new() { ["session_id"] = session, ["height"] = terminalHeight.Value });
        }

        protected override Size MeasureContent(LayoutPass pass, in Constraints constraints, in Edges padding)
        {
            var size = base.MeasureContent(pass, constraints, padding);
            if (size.Width <= 0 || size.Height <= 0 || measured == size || WindowHost is not { } host) return size;
            measured = size;
            if (!scheduled)
            {
                scheduled = true;
                // Use the allocated pane, including a zoomed pane. Updating outside layout
                // avoids mounting or tearing down a native child during a split measurement.
                host.AppWindow.Post(() =>
                {
                    scheduled = false;
                    if (!IsMounted) return;
                    extent.Value = measured;
                    wide.Value = measured.Width >= 680;
                });
            }
            return size;
        }
    }
}
