using System.Globalization;
using Fuju;
using Fuju.Theming;
using static Fuju.UI;
using static Fuju.Fluent.FluentColors;

namespace Tcode;

internal sealed class ActivityPage(Workspace workspace, Action<string, Guid> select)
{
    public Node Build() => new Dashboard(workspace, select).Grow().MinHeight(0).MinWidth(0);

    private sealed class Dashboard(Workspace workspace, Action<string, Guid> select) : Component
    {
        private readonly Signal<string> project = new("");
        private readonly Signal<int> count = new(20);

        protected override Node Build()
        {
            var window = AppWindow.Current;
            var unmounted = Unmounted;
            var state = new Signal<View>(workspace.Snapshot());
            var directories = new Signal<string[]>(state.Peek().Data.Projects);
            int posted = 0;
            void Refresh()
            {
                if (unmounted.IsCancellationRequested || Interlocked.Exchange(ref posted, 1) != 0) return;
                try { window.Post(Update); }
                catch (InvalidOperationException) when (unmounted.IsCancellationRequested) { }
            }
            void Update()
            {
                Interlocked.Exchange(ref posted, 0);
                if (unmounted.IsCancellationRequested) return;
                var next = workspace.Snapshot();
                var previous = state.Peek();
                directories.Value = next.Data.Projects;
                if (next.Active.Count != previous.Active.Count ||
                    next.Active.Any(p => !previous.Active.TryGetValue(p.Key, out var prior) || prior != p.Value) ||
                    next.Data.Threads.Length != previous.Data.Threads.Length ||
                    next.Data.Threads.Zip(previous.Data.Threads).Any(pair =>
                        pair.First.Id != pair.Second.Id || pair.First.Title != pair.Second.Title ||
                        pair.First.Archived != pair.Second.Archived || pair.First.Updated != pair.Second.Updated ||
                        pair.First.Queue.Length != pair.Second.Queue.Length ||
                        pair.First.Messages.Length != pair.Second.Messages.Length))
                    state.Value = next;
            }
            workspace.Changed += Refresh;
            unmounted.Register(() => workspace.Changed -= Refresh);
            Refresh();

            return ScrollView(Column(
                Text("Activity & usage").TextStyle(FluentTextStyles.Title).Wrap(),
                Dynamic(() => ComboBox(() => project.Value.Length == 0 ? "All projects" : project.Value,
                    value =>
                    {
                        count.Value = 20;
                        project.Value = value == "All projects" ? "" : value;
                    }, ["All projects", .. directories.Value])
                    .AccessibleName("Activity project").TestId("activity-project").MinWidth(0)),
                Dynamic(() => Report(state.Value, project.Value)))
                .AlignItems(Align.Stretch).Padding(16).Gap(10).MaxWidth(900)).Grow().MinHeight(0);
        }

        private Node Report(View state, string path)
        {
            var threads = state.Data.Threads.Where(t => path.Length == 0 || path == t.Directory)
                .OrderByDescending(t => t.Updated).ToArray();
            if (threads.Length == 0)
                return SettingsCard("No activity yet", "Send a prompt to start tracking activity.", FluentIcons.Chat20Regular);
            var active = threads.Where(t => state.Active.ContainsKey(t.Id))
                .OrderByDescending(t => state.Active[t.Id] != null).ToArray();
            int pending = active.Count(t => state.Active[t.Id] != null);
            var panel = Column(Row(Metric("Threads", threads.Length), Metric("Running", active.Length - pending),
                Metric("Approval", pending)).AlignItems(Align.Stretch).Gap(8)).Gap(8).AlignItems(Align.Stretch);

            if (active.Length != 0)
            {
                panel.Add(Heading("Live"));
                foreach (var thread in active)
                    panel.Add(ThreadLink(thread, state.Active[thread.Id] != null ? "Needs approval" : "Running"));
            }

            panel.Add(Heading("By agent"));
            panel.Add(Caption("Input and output tokens from agent reports, including archived threads. Context limits are excluded."));
            foreach (var group in threads.GroupBy(t => t.Agent.Provider).OrderByDescending(g => g.Count()))
            {
                var usage = Usage.From(group);
                panel.Add(Column(
                        Wrap(Text(Profile.Name(group.Key)).TextStyle(FluentTextStyles.BodyStrong),
                            Caption($"Threads {group.Count()} · Prompts {usage.Prompts}")).Gap(8),
                        Text(usage.Description).Wrap())
                    .Gap(6).Padding(12).CornerRadius(6).Background(CardBackgroundFillColorDefault)
                    .Border(1, CardStrokeColorDefault).TestId($"usage-{group.Key}"));
            }

            var recent = threads.Where(t => !state.Active.ContainsKey(t.Id)).ToArray();
            if (recent.Length == 0) return panel;
            panel.Add(Heading("Last prompt by day"));
            foreach (var group in recent.Take(count.Value).GroupBy(t => t.Updated.LocalDateTime.Date))
            {
                panel.Add(Caption(group.Key.ToString("D")).Padding(0, 6));
                foreach (var thread in group)
                    panel.Add(ThreadLink(thread, thread.Updated.LocalDateTime.ToString("t")));
            }
            if (count.Value < recent.Length)
                panel.Add(Button("Show more", () => count.Value += 20).TestId("activity-more"));
            return panel;
        }

        private Node ThreadLink(Conversation thread, string status)
        {
            var name = Path.GetFileName(thread.Directory);
            string folder = string.IsNullOrEmpty(name) ? thread.Directory : name;
            string detail = $"{status} · {folder} · {Profile.Name(thread.Agent.Provider)}";
            if (thread.Queue.Length != 0) detail += $" · {thread.Queue.Length} queued";
            if (thread.Archived) detail += " · Restore and open";
            var context = thread.Messages.LastOrDefault(m => m.Role == "usage" && m.Text.EndsWith(" tokens", StringComparison.Ordinal));
            if (context != null) detail += $" · Context {context.Text}";
            return SettingsCard(thread.Title, detail, FluentIcons.Chat20Regular, onClick: () =>
            {
                if (thread.Archived) workspace.Archive(thread.Id, false);
                select(thread.Directory, thread.Id);
            }).ToolTip(thread.Directory).TestId($"activity-{thread.Id}");
        }

        private static Node Metric(string title, int value) =>
            Column(Text(value.ToString("N0")).TextStyle(FluentTextStyles.Subtitle), Caption(title))
                .Padding(10).Gap(2).Grow().MinWidth(0).CornerRadius(6)
                .Background(CardBackgroundFillColorDefault).Border(1, CardStrokeColorDefault);

        private static TextNode Heading(string title) =>
            Text(title).TextStyle(FluentTextStyles.Subtitle).Padding(0, 10, 0, 2);

        private static TextNode Caption(string text) =>
            Text(text).TextStyle(FluentTextStyles.Caption).Color(TextFillColorSecondary).Wrap();
    }

    private readonly record struct Usage(int Prompts, decimal? Input, decimal? Output)
    {
        public string Description => Input == null && Output == null
            ? "No token counts reported"
            : $"{Input?.ToString("N0") ?? "–"} input · {Output?.ToString("N0") ?? "–"} output";

        public static Usage From(IEnumerable<Conversation> threads)
        {
            int prompts = 0;
            decimal? input = null;
            decimal? output = null;
            foreach (var message in threads.SelectMany(t => t.Messages))
            {
                if (message.Role == "user") prompts++;
                if (message.Role != "usage" || message.Text.Split(' ', StringSplitOptions.RemoveEmptyEntries)
                    is not ["↑", var sent, "↓", var received]) continue;
                if (long.TryParse(sent, NumberStyles.None, CultureInfo.InvariantCulture, out long i))
                    input = input.GetValueOrDefault() + i;
                if (long.TryParse(received, NumberStyles.None, CultureInfo.InvariantCulture, out long o))
                    output = output.GetValueOrDefault() + o;
            }
            return new Usage(prompts, input, output);
        }
    }
}
