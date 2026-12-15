using System.Text;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using Fuju.Input;
using Fuju.Theming;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

internal sealed partial class BrowserRoot : Component
{
    private readonly Locale locale = new((string?)DevicePreferences.Read("language") ?? BrowserSession.Language);
    private Machines? machines;
    [State] private partial bool Ready { get; set; }
    [State] private partial bool Checked { get; set; }
    [State] private partial bool Busy { get; set; }
    [State] private partial string Failure { get; set; } = "";
    private AppWindow window = null!;
    private string Label(string key) => locale.Get("web_auth." + key);
    internal Task<bool> ConfirmQuit() => machines?.ConfirmQuit() ?? Task.FromResult(true);

    protected override Node Build()
    {
        window = AppWindow.Current;
        _ = Authenticate(null);
        return Dynamic(() => Ready ? new WindowMenuAnchor(machines ??= new Machines()) : Form());
    }

    private async Task Authenticate(string? password)
    {
        if (Busy) return;
        Busy = true;
        Failure = "";
        string? message = null;
        try
        {
            if (password == null) await BrowserSession.CheckAsync(Unmounted).ConfigureAwait(false);
            else message = await BrowserSession.SignInAsync(password, Unmounted).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (Unmounted.IsCancellationRequested) { return; }
        catch (Exception) { message = "network"; }
        window.Post(() =>
        {
            if (Unmounted.IsCancellationRequested) return;
            Failure = message == null ? "" : Label(message);
            if (message == "conflict") { BrowserSession.Reload(); return; }
            Checked = BrowserSession.Current["configured"] != null;
            Ready = BrowserSession.SignedIn;
            Busy = false;
        });
    }

    private Node Form()
    {
        bool setup = BrowserSession.Setup;
        var panel = Column(Text("Tcode").Font(Design.Sans).FontSize(30).FontWeight(600).Color(Design.Ink),
            Text(Label(setup ? "description" : "sign_in")).Color(Design.Muted).FontSize(14).LineHeight(21).Wrap())
            .AlignItems(Align.Stretch).Gap(16).MaxWidth(384).Padding(24);
        Node Error() => Show(() => Failure.Length > 0, () => Text(() => Failure).Color(Design.Negative).Wrap().FontSize(14));
        if (Checked)
        {
            var password = PasswordBox("").AccessibleName(Label("password")).Placeholder(Label("password")).Height(42);
            var confirm = PasswordBox("").AccessibleName(Label("confirm")).Placeholder(Label("confirm")).Height(42);
            void Submit()
            {
                if (Busy) return;
                if (BrowserSession.Setup)
                {
                    if (password.Text.EnumerateRunes().Count() < 8 || Encoding.UTF8.GetByteCount(password.Text) > 1024) { Failure = Label("minimum"); return; }
                    if (password.Text != confirm.Text) { Failure = Label("mismatch"); return; }
                }
                _ = Authenticate(password.Text);
            }
            password.OnKeyDown(e => { if (e.Key == Key.Enter) { Submit(); e.Handled = true; } });
            confirm.OnKeyDown(e => { if (e.Key == Key.Enter) { Submit(); e.Handled = true; } });
            panel.Add(password);
            if (setup) panel.Add(confirm);
            panel.Add(Error());
            panel.Add(AccentButton(Label(setup ? "setup" : "login"), Submit).Enabled(() => !Busy).Height(42));
        }
        else
        {
            panel.Add(Error());
            panel.Add(Show(() => !Busy, () => AccentButton(locale.Get("providers.login.retry"), () => _ = Authenticate(null))));
        }
        return Column(Row(panel.Grow()).Justify(Justify.Center)).AlignItems(Align.Stretch)
            .Justify(Justify.Center).Grow().Padding(12).Background(Design.Canvas);
    }
}
