#if TCODE_DESKTOP
using Fuju;
using Fuju.Imaging;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Machines
{
    internal bool UseTray { get; init; }

    private void StartTray()
    {
        if (!UseTray) return;
        var mac = OperatingSystem.IsMacOS();
        var tray = new TrayIcon
        {
            Icon = ImageSource.FromResource(typeof(Machines).Assembly, mac ? "Tcode.Tray.Template" : "Tcode.Tray.Color"),
            IsTemplate = mac,
            ToolTip = "Tcode",
            Activated = window.Activate
        };
        Unmounted.Register(tray.Dispose);
        string? last = null;
        void Refresh()
        {
            var rows = workspaces.SelectMany(pair => pair.Value.TrayThreads().Select(item =>
                (Host: pair.Key, item.Id, item.Title, item.State))).OrderBy(item => item.State switch
                {
                    "waiting" => 0, "failed" => 1, "working" => 2, _ => 3
                }).ToArray();
            int waiting = rows.Count(row => row.State == "waiting");
            var visible = rows.Take(12).ToArray();
            var key = machineLanguage + "|" + rows.Length + "|" + waiting + "|" + string.Join("|", visible);
            if (last == key) return;
            last = key;
            tray.ToolTip = waiting == 0 ? "Tcode" : locale.Get("tray.tooltip_waiting").Replace("%{count}", waiting.ToString());
            var menu = new List<MenuEntry> { MenuFlyoutItem(locale.Get("tray.open"), window.Activate) };
            foreach (var row in visible)
            {
                var label = locale.Get("tray." + row.State) + " · " + row.Title;
                menu.Add(MenuFlyoutItem(label, () =>
                {
                    window.Activate();
                    if (!workspaces.TryGetValue(row.Host, out var target)) return;
                    ShowHost(row.Host);
                    target.RequestThread(row.Id, null);
                }));
            }
            if (rows.Length > visible.Length) menu.Add(MenuFlyoutItem(locale.Get("tray.see_all"), window.Activate));
            menu.Add(MenuFlyoutItem(locale.Get("tray.settings"), () =>
            {
                window.Activate();
                ShowHost("");
                WorkspaceFor("").Page = "settings";
            }));
            menu.Add(MenuFlyoutItem(locale.Get("quit.menu_item"), () => _ = App.Current.Quit()));
            tray.Menu = [..menu];
        }
        Refresh();
        _ = RefreshTray(Refresh, Unmounted);
    }

    private static async Task RefreshTray(Action refresh, CancellationToken stop)
    {
        var timer = new PeriodicTimer(TimeSpan.FromSeconds(2));
        stop.Register(timer.Dispose);
        try
        {
            while (await timer.WaitForNextTickAsync(stop)) refresh();
        }
        catch (OperationCanceledException) when (stop.IsCancellationRequested) { }
    }
}

public sealed partial class Workspace
{
    internal IEnumerable<(string Id, string Title, string State)> TrayThreads()
    {
        foreach (var row in OrderActiveThreads(GroupThreads("")))
        {
            var id = Field(row, "id");
            string state = ThreadStatus(id, row, Common.Activity?[id]).Verb switch
            {
                "waiting_approval" or "waiting_input" => "waiting",
                "working" or "background" => "working",
                "failed" => "failed",
                _ => "recent"
            };
            yield return (id, Field(row, "title").ReplaceLineEndings(" "), state);
        }
    }
}
#endif
