using System.Text.Json;
using Fuju;
using Fuju.Theming;
using static Fuju.UI;
using static Fuju.Fluent.FluentColors;

namespace Tcode;

internal sealed partial class Shell
{
    private void ChooseProject(string value)
    {
        try
        {
            string directory = workspace.Open(value);
            query.Value = "";
            archived.Value = false;
            Select(directory, Guid.Empty);
            error.Value = "";
        }
        catch (Exception ex) { error.Value = ex.Message; }
    }

    private Node OpenProject()
    {
        var path = new Signal<string>(Environment.CurrentDirectory);
        return ScrollView(Column(
            Icon(FluentIcons.Code24Color).Width(42).Height(42).AlignSelf(Align.Start),
            Text("Choose a workspace").TextStyle(FluentTextStyles.Title).Wrap(),
            Text("Use a folder on the computer running Tcode. Only open projects you trust.").Wrap().Color(TextFillColorSecondary),
            TextField(() => path.Value, value => path.Value = value).Header("Project directory").AccessibleName("Project directory").TestId("path"),
            Row(AccentButton("Open folder", () => ChooseProject(path.Peek())).Enabled(() => !string.IsNullOrWhiteSpace(path.Value)).TestId("confirm-open"),
                Show(() => window == app.Desktop && FilePicker.CanPickFolder, () => Button("Browse", async () =>
                {
                    try
                    {
                        if (await FilePicker.PickFolder() is { LocalPath: { } local }) ChooseProject(local);
                    }
                    catch (Exception ex) { error.Value = ex.Message; }
                }))).Gap(8),
            Dynamic(() =>
            {
                _ = libraryVersion.Value;
                var recent = Column().AlignItems(Align.Stretch).Gap(6);
                if (state.Data.Projects.Length > 0)
                    recent.Add(Text("Recent projects").TextStyle(FluentTextStyles.BodyStrong).Padding(0, 10));
                foreach (string folder in state.Data.Projects)
                    recent.Add(SettingsCard(FolderName(folder), folder, FluentIcons.Folder20Regular, onClick: () => ChooseProject(folder)));
                return recent;
            })).AlignItems(Align.Stretch).Gap(14).Padding(22).MaxWidth(780)).Grow();
    }

    private Node Preferences()
    {
        var provider = new Signal<Harness>(profile.Peek().Provider);
        var themes = Enum.GetValues<ThemeMode>();
        var providers = Enum.GetValues<Harness>();
        return ScrollView(Column(
            Text("Appearance").TextStyle(FluentTextStyles.Subtitle),
            SettingsCard("Theme", icon: FluentIcons.Color20Regular, content:
                ComboBox(() => app.Appearance.Value.ToString(), value =>
                {
                    AppTheme.Mode = app.Appearance.Value = Enum.Parse<ThemeMode>(value);
                }, themes.Select(t => t.ToString()).ToArray()).AccessibleName("Theme")),
            Text("Browser access").TextStyle(FluentTextStyles.Subtitle).Padding(0, 6),
            Dynamic(WebOptions),
            Text("Coding agents").TextStyle(FluentTextStyles.Subtitle).Padding(0, 6),
            Text("Use a locally installed CLI. Sign in through its own terminal command. Changes apply to new threads.").Wrap(),
            ComboBox(() => Profile.Name(provider.Value),
                value => provider.Value = providers.First(p => Profile.Name(p) == value),
                providers.Select(Profile.Name).ToArray()).AccessibleName("Agent profile").TestId("profile"),
            Dynamic(() => ProfileEditor(provider.Value)),
            Text("Storage").TextStyle(FluentTextStyles.Subtitle).Padding(0, 6),
            SettingsCard("Conversation library", LibraryStore.DefaultPath(), FluentIcons.Folder20Regular),
            Caption("Tcode 2.0 preview").Padding(0, 8))
            .Padding(18).Gap(10).MaxWidth(840).AlignItems(Align.Stretch)).Grow();
    }

    private Node WebOptions()
    {
        if (window != app.Desktop)
            return SettingsCard("Connected to Tcode", "This tab shares the host’s projects and sessions.", FluentIcons.Globe20Regular);
        var server = app.Server.Value;
        return Column(
            Text("Anyone with this link can use your files, agents and terminal. Share only with your own devices.").Wrap(),
            SettingsCard("Serve this workspace", server == null ? "Off" : server.Url.GetLeftPart(UriPartial.Authority),
                FluentIcons.Globe20Regular,
                server == null ? Button("Start", app.StartWeb).TestId("start-web") : Button("Stop", app.StopWeb).TestId("stop-web")),
            Dynamic(() => server == null ? null :
                Wrap(Text(() => $"{server.ConnectionCount} connected").Color(TextFillColorSecondary),
                    Button("Copy link", async () =>
                    {
                        app.Notice.Value = window.Clipboard is { } cb && await cb.SetTextAsync(server.Url.AbsoluteUri)
                            ? "Link copied." : "Clipboard unavailable.";
                    }), Button("Open browser", async () =>
                    {
                        if (!await UriLauncher.Open(server.Url.AbsoluteUri)) app.Notice.Value = "Could not open your browser.";
                    })).Gap(8)),
            Text(() => app.Notice.Value).Wrap().Color(TextFillColorSecondary))
            .AlignItems(Align.Stretch).Gap(8);
    }

    private Node ProfileEditor(Harness kind)
    {
        var configuration = workspace.Snapshot().Data.Resolve(kind);
        var model = new Signal<string>(configuration.Model ?? "");
        var program = new Signal<string>(configuration.Executable ?? CliAgent.Executable(kind));
        var arguments = new Signal<string>(JsonSerializer.Serialize(configuration.Arguments ?? [], WorkspaceJson.Default.StringArray));
        var feedback = new Signal<string>("");
        void Save()
        {
            try
            {
                var args = JsonSerializer.Deserialize(arguments.Peek(), WorkspaceJson.Default.StringArray);
                if (args == null || args.Any(x => x == null || x.Contains('\0')))
                    throw new ArgumentException("Enter arguments as a JSON array of strings.");
                var executable = program.Peek().Trim();
                if (executable == "" && kind == Harness.Acp) throw new ArgumentException("Enter the ACP agent executable.");
                var next = new Profile(kind, model.Peek().Trim() is { Length: > 0 } m ? m : null,
                    executable.Length == 0 || executable == CliAgent.Executable(kind) ? null : executable, args);
                workspace.SetDefault(next);
                if (selected.Peek() == Guid.Empty) profile.Value = next;
                feedback.Value = $"{Profile.Name(kind)} saved as the default for new threads.";
            }
            catch (Exception ex) { feedback.Value = ex.Message; }
        }
        return Column(
            TextField(() => program.Value, v => program.Value = v).Header("Executable").AccessibleName("Executable").TestId("executable"),
            TextField(() => model.Value, v => model.Value = v).Header("Model").Placeholder("Agent default").AccessibleName("Model"),
            TextField(() => arguments.Value, v => arguments.Value = v).Header("Additional arguments (JSON array)").AccessibleName("Additional arguments"),
            AccentButton("Save as default", Save).AlignSelf(Align.Start).TestId("save-agent"),
            Text(() => feedback.Value).Wrap().Color(TextFillColorSecondary))
            .Gap(10).Padding(14).AlignItems(Align.Stretch).CornerRadius(8)
            .Background(CardBackgroundFillColorDefault).Border(1, CardStrokeColorDefault);
    }
}
