using Fuju;
using Fuju.Theming;
using static Fuju.UI;
using static Fuju.Fluent.FluentColors;

namespace Tcode;

internal sealed class CollaborationPage(Workspace workspace, string directory, Action<string, Guid> select)
{
    private sealed record Comparison(string Prompt, Guid[] Threads);
    private readonly Signal<string> prompt = new("");
    private readonly Signal<Harness[]> participants = new([]);
    private readonly Signal<bool> confirmed = new(false);
    private readonly Signal<Comparison?> comparison = new(null);
    private readonly Signal<string> draft = new("");
    private readonly Signal<bool> editing = new(false);
    private readonly Signal<Harness> judge = new(workspace.Snapshot().Data.DefaultAgent);
    private readonly Signal<Guid?> synthesis = new(null);
    private readonly Signal<string> notice = new("");

    public Node Build() => ScrollView(Column(
        Text("Collaboration").TextStyle(FluentTextStyles.Title).Wrap(),
        Caption(directory),
        Show(() => notice.Value.Length != 0, () => Text(() => notice.Value).Wrap().Color(SystemFillColorCritical)),
        Dynamic(() => comparison.Value is { } round
            ? new Results(this, workspace, round) : Setup()))
        .AlignItems(Align.Stretch).Gap(10).Padding(16).MaxWidth(840)).Grow().MinHeight(0);

    private static TextNode Caption(string text) =>
        Text(text).TextStyle(FluentTextStyles.Caption).Color(TextFillColorSecondary).Wrap();

    private static Profile[] Profiles(Library library) => Enum.GetValues<Harness>().Select(library.Resolve)
        .Where(p => p.Provider != Harness.Acp || !string.IsNullOrWhiteSpace(p.Executable)).ToArray();

    private Node Setup()
    {
        var profiles = Profiles(workspace.Snapshot().Data);
        var options = Wrap().Gap(12);
        foreach (var profile in profiles)
        {
            string name = Profile.Name(profile.Provider);
            if (!string.IsNullOrWhiteSpace(profile.Model)) name += " · " + profile.Model;
            options.Add(CheckBox(name, () => participants.Value.Contains(profile.Provider), selected =>
            {
                confirmed.Value = false;
                participants.Value = selected ? [.. participants.Peek(), profile.Provider]
                    : participants.Peek().Where(p => p != profile.Provider).ToArray();
            }).TestId($"member-{profile.Provider}"));
        }
        return Column(
            Text("Compare independent answers").TextStyle(FluentTextStyles.Subtitle).Wrap(),
            Text("Choose at least two agents. Each gets the same prompt in a separate thread.").Wrap(),
            options,
            TextArea(() => prompt.Value, text => { prompt.Value = text; confirmed.Value = false; }).Height(146)
                .Placeholder("What should each agent investigate?").AccessibleName("Shared prompt").TestId("shared-prompt"),
            Text("All agents run in the same working tree. Concurrent edits can conflict. Use read-only tasks or separate worktrees for changes.")
                .Wrap().Padding(10).CornerRadius(6).Background(SystemFillColorCautionBackground),
            CheckBox("I accept the shared working tree", () => confirmed.Value, value => confirmed.Value = value)
                .TestId("shared-tree"),
            AccentButton("Start comparison", () => Start(profiles)).AlignSelf(Align.Start)
                .Enabled(() => confirmed.Value && participants.Value.Length >= 2 && !string.IsNullOrWhiteSpace(prompt.Value))
                .TestId("start-comparison")
        ).Gap(14).AlignItems(Align.Stretch);
    }

    private void Start(Profile[] profiles)
    {
        var selected = profiles.Where(p => participants.Peek().Contains(p.Provider)).ToArray();
        string text = prompt.Peek();
        if (!confirmed.Peek() || selected.Length < 2 || string.IsNullOrWhiteSpace(text) || comparison.Peek() != null) return;
        confirmed.Value = false;
        notice.Value = "";
        var ids = new List<Guid>();
        try
        {
            foreach (var profile in selected)
            {
                var id = workspace.Create(directory, profile, text);
                ids.Add(id);
                var thread = workspace.Snapshot().Data.Find(id)!;
                workspace.Rename(id, $"{Profile.Name(profile.Provider)} · {thread.Title}");
            }
        }
        catch (Exception ex) { notice.Value = ex.Message; }
        if (ids.Count > 0) comparison.Value = new(text, ids.ToArray());
    }

    private void Open(Guid id)
    {
        if (workspace.Snapshot().Data.Find(id)?.Archived == true) workspace.Archive(id, false);
        select(directory, id);
    }

    private sealed class Results(CollaborationPage owner, Workspace workspace, Comparison round) : Component
    {
        protected override Node Build()
        {
            var window = AppWindow.Current;
            var unmounted = Unmounted;
            var view = new Signal<View>(workspace.Snapshot());
            int posted = 0;
            void Refresh()
            {
                if (unmounted.IsCancellationRequested || Interlocked.Exchange(ref posted, 1) != 0) return;
                try
                {
                    window.Post(() =>
                    {
                        Interlocked.Exchange(ref posted, 0);
                        if (unmounted.IsCancellationRequested) return;
                        var state = workspace.Snapshot();
                        var previous = view.Peek();
                        if (round.Threads.Any(id => state.Data.Find(id) != previous.Data.Find(id) ||
                            previous.Active.TryGetValue(id, out var prior) != state.Active.TryGetValue(id, out var current) ||
                            prior != current)) view.Value = state;
                    });
                }
                catch (InvalidOperationException) when (unmounted.IsCancellationRequested) { }
            }

            workspace.Changed += Refresh;
            unmounted.Register(() => workspace.Changed -= Refresh);
            Refresh();
            return Column(
                Text("Shared prompt").TextStyle(FluentTextStyles.BodyStrong),
                Text(round.Prompt).Wrap().Selectable(),
                Dynamic(() => owner.Answers(round, view.Value)),
                Dynamic(() => owner.synthesis.Value is { } id
                    ? Button("Open synthesis", () => owner.Open(id))
                    : owner.editing.Value ? owner.Editor() : null)
            ).AlignItems(Align.Stretch).Gap(10);
        }
    }

    private Node Answers(Comparison round, View state)
    {
        var body = Column().Gap(10).AlignItems(Align.Stretch);
        var answers = new List<string>();
        bool running = false;
        foreach (var id in round.Threads)
        {
            if (state.Data.Find(id) is not { } thread) continue;
            var turn = thread.Messages.Skip(1).TakeWhile(m => m.Role != "user").ToArray();
            bool busy = state.Active.TryGetValue(id, out var permission) && turn.Length == thread.Messages.Length - 1;
            running |= busy;
            var response = string.Join("\n\n", turn.Where(m => m.Role == "assistant").Select(m => m.Text));
            var failure = turn.LastOrDefault(m => m.Role == "error");
            bool stopped = turn.LastOrDefault() is { Role: "status", Text: "Stopped" };
            string status = busy ? permission != null ? "Needs approval" : "Running" :
                failure != null ? "Failed" : stopped ? "Stopped" : "Finished";
            var label = Profile.Name(thread.Agent.Provider);
            if (!string.IsNullOrWhiteSpace(thread.Agent.Model)) label += " · " + thread.Agent.Model;
            if (!busy && !stopped && failure == null && !string.IsNullOrWhiteSpace(response))
                answers.Add($"## {label}\n\n{response}");
            var detail = failure?.Text ?? response;
            if (thread.Archived) status += " · Restore and open";
            var card = Column(SettingsCard(label, status, FluentIcons.Bot20Regular, onClick: () => Open(id))
                .TestId($"open-{thread.Agent.Provider}")).Gap(4).AlignItems(Align.Stretch);
            if (detail.Length != 0)
                card.Add(ScrollView(Text(detail).Selectable().Wrap()).MaxHeight(146));
            body.Add(card);
        }
        if (!running)
        {
            if (answers.Count < 2)
                body.Add(Caption("Synthesis requires at least two completed answers."));
            var actions = Wrap().Gap(10);
            if (!editing.Value && synthesis.Value == null && answers.Count >= 2)
                actions.Add(Button("Prepare synthesis", () =>
                {
                    draft.Value = $"Compare these answers and synthesize a response to the original request.\n\n# Request\n\n{round.Prompt}\n\n# Answers\n\n{string.Join("\n\n", answers)}";
                    editing.Value = true;
                }).TestId("prepare-synthesis"));
            actions.Add(SubtleButton("New comparison", () =>
            {
                comparison.Value = null;
                draft.Value = "";
                editing.Value = false;
                synthesis.Value = null;
                notice.Value = "";
            }));
            body.Add(actions);
        }
        return body;
    }

    private Node Editor()
    {
        var profiles = Profiles(workspace.Snapshot().Data);
        return Column(
            Text("Review synthesis").TextStyle(FluentTextStyles.Subtitle),
            Caption("Edit the exact prompt below. Only this text will be sent to the selected agent in a new thread."),
            ComboBox(() => Profile.Name(judge.Value), name => judge.Value = profiles.First(p => Profile.Name(p.Provider) == name).Provider,
                profiles.Select(p => Profile.Name(p.Provider)).ToArray()).AccessibleName("Synthesis agent").TestId("synthesis-agent"),
            TextArea(() => draft.Value, text => draft.Value = text).Height(220)
                .AccessibleName("Synthesis prompt").TestId("synthesis-prompt"),
            AccentButton("Send synthesis", () =>
            {
                if (synthesis.Peek() != null || string.IsNullOrWhiteSpace(draft.Peek())) return;
                try
                {
                    var profile = profiles.First(p => p.Provider == judge.Peek());
                    var id = workspace.Create(directory, profile, draft.Peek());
                    synthesis.Value = id;
                    var thread = workspace.Snapshot().Data.Find(id)!;
                    workspace.Rename(id, $"Synthesis · {thread.Title}");
                    Open(id);
                }
                catch (Exception ex) { notice.Value = ex.Message; }
            }).Enabled(() => !string.IsNullOrWhiteSpace(draft.Value)).AlignSelf(Align.Start).TestId("send-synthesis")
        ).AlignItems(Align.Stretch).Gap(8);
    }
}
