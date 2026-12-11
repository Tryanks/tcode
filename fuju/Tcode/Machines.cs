using System.Text.Json.Nodes;
using Fuju;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Machines : Component
{
    private readonly Locale locale = new();
    private readonly StateList<string> open = new();
    private readonly StateList<JsonNode> paired = new();
    [State] public partial string Selected { get; set; } = "";
    [State] public partial bool Choosing { get; set; }
    [State] public partial string Invitation { get; set; } = "";
    [State] public partial string Failure { get; set; } = "";

    private static bool Mobile => OperatingSystem.IsAndroid() || OperatingSystem.IsIOS();

    private readonly string? initialInvitation;

    public Machines()
    {
        var args = Environment.GetCommandLineArgs();
        string? Argument(string name) => Array.IndexOf(args, name) is var index && index >= 0 && index + 1 < args.Length
            ? args[index + 1] : null;
        Selected = Argument("--connect") ?? "";
        if (!Mobile || Selected.Length > 0) open.Add(Selected);
        initialInvitation = Argument("--pair");
        Invitation = initialInvitation ?? "";
    }

    protected override Node Build()
    {
        if (initialInvitation != null && !OperatingSystem.IsBrowser()) _ = Pair();
        else if (Mobile && !Reactive.Untracked(() => open.Count > 0)) _ = RestoreMobile();
        return Column(
            Show(() => Choosing, Picker),
            For(() => open, id => id, id => new Workspace(id, ShowMachines)
                .Visible(() => !Choosing && Selected == id).Grow())
        ).Font(FontFamily.FromResource(typeof(Machines).Assembly, "Tcode.Fonts.DMSans")).AlignItems(Align.Stretch).Grow();
    }

    private async Task RestoreMobile()
    {
        await ReadMachines();
        if (paired.Count > 0 && (string?)paired[0]["host_id"] is { } id) ShowHost(id);
        else Choosing = true;
    }

    private void ShowMachines()
    {
        Choosing = true;
        if (!OperatingSystem.IsBrowser()) _ = ReadMachines();
    }

    private async Task ReadMachines()
    {
        try
        {
            var hosts = await Connection.ListHostsAsync();
            paired.Clear();
            foreach (var host in hosts.OfType<JsonNode>()) paired.Add(host);
        }
        catch (Exception ex) { Failure = ex.Message; }
    }

    private void ShowHost(string id)
    {
        if (!open.Contains(id)) open.Add(id);
        Selected = id;
        Failure = "";
        Choosing = false;
    }

    private async Task Pair()
    {
        try
        {
            var id = await Connection.PairAsync(Invitation.Trim());
            Invitation = "";
            ShowHost(id);
        }
        catch (Exception ex) { Failure = ex.Message; Choosing = true; }
    }

    private Node Picker()
    {
        var content = Column(Text(locale.Get("hosts.title")).FontSize(26)).Gap(10).Padding(20);
        if (!Mobile) content.Add(Button(locale.Get("hosts.this_computer"), () => ShowHost("")));
        if (!OperatingSystem.IsBrowser())
        {
            content.Add(For(() => paired, h => h["host_id"]!.ToString(),
                h => Button((string?)h["name"] ?? h["host_id"]!.ToString(), () => ShowHost(h["host_id"]!.ToString()))));
            content.Add(TextField(() => Invitation, v => Invitation = v).Header(locale.Get("hosts.pair.invitation"))
                .Placeholder(locale.Get("hosts.pair.invitation_placeholder")));
            content.Add(AccentButton(locale.Get("hosts.pair.action"), Pair).Enabled(() => Invitation.Length > 0));
        }
        content.Add(Text(() => Failure));
        return ScrollView(content).Grow();
    }
}
