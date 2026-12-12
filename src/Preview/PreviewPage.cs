using Fuju;
using Fuju.Input;
using Fuju.WebView;
using static Fuju.UI;

namespace Tcode;

internal sealed class PreviewPage(bool desktop) : IDisposable
{
    private readonly Scope lifetime = new(null);
    private readonly Signal<string> address = new("");
    private readonly Signal<string> error = new("");
    private readonly Signal<WebPage?> page = new(null);

    public Node Build()
    {
        bool embedded = desktop && AppWindow.Current.NativeHandle != 0 && WebViewBackends.DetectEnvironment().IsRuntimeAvailable;
        return Column(
            Text("Web preview").TextStyle(FluentTextStyles.Subtitle),
            Row(
                TextField(() => address.Value, value => { address.Value = value; error.Value = ""; })
                    .Placeholder("http://localhost:3000").AccessibleName("Preview address")
                    .Grow().MinWidth(0).OnKeyDown(e =>
                    {
                        if (e.Key != NamedKey.Enter || e.Modifiers != KeyModifiers.None) return;
                        e.Handled = true;
                        _ = Open(embedded);
                    }),
                AccentButton(embedded ? "Go" : desktop ? "Open in browser" : "Open in new tab", () => Open(embedded))
                    .Enabled(() => !string.IsNullOrWhiteSpace(address.Value)))
                .Gap(8).AlignItems(Align.Center),
            Show(() => embedded && OperatingSystem.IsLinux() &&
                    (!File.Exists("/usr/bin/bwrap") || !File.Exists("/usr/bin/xdg-dbus-proxy")),
                () => Text("WPE WebKit may run without a sandbox. Install bubblewrap and xdg-dbus-proxy before previewing untrusted sites.")
                    .Wrap().Color(FluentColors.SystemFillColorCaution)),
            Show(() => error.Value.Length > 0, () => Text(() => error.Value).Wrap().Selectable()
                .Color(FluentColors.SystemFillColorCritical)),
            Dynamic(() => page.Value is { } view ? Browser(view) :
                Text(!desktop ? "Opens in this browser. Localhost refers to the device displaying this tab."
                    : embedded ? "Enter an HTTP or HTTPS address to preview a running site."
                    : "The embedded browser is unavailable. Open the site in your default browser instead.")
                    .Wrap().Color(FluentColors.TextFillColorSecondary)))
            .AlignItems(Align.Stretch).Gap(10).Padding(12).Grow().MinWidth(0).MinHeight(0);
    }

    private Node Browser(WebPage view) => Column(
        Wrap(
            SubtleButton("Back", view.GoBack).Enabled(() => view.CanGoBack),
            SubtleButton("Forward", view.GoForward).Enabled(() => view.CanGoForward),
            Dynamic(() => view.IsLoading ? SubtleButton("Stop", view.Stop) : SubtleButton("Reload", view.Reload)),
            Button("Open in browser", () => Open(false)))
            .Gap(4, 4),
        Show(() => view.IsLoading, () => ProgressBar()),
        Show(() => view.Backend == WebViewBackendKind.Auto, () =>
            Text("Could not start the embedded browser. Choose Open in browser to continue.").Wrap()),
        WebViewUI.WebView(view).Grow().MinHeight(0),
        Text(() => view.Title).TextStyle(FluentTextStyles.Caption).MaxLines(1)
            .Color(FluentColors.TextFillColorSecondary))
        .AlignItems(Align.Stretch).Gap(6).Grow().MinHeight(0);

    private static bool Allowed(Uri? uri) =>
        uri is { IsAbsoluteUri: true, Scheme: "https" or "http", UserInfo.Length: 0, Host.Length: > 0 };

    private static Uri? ParseAddress(string input)
    {
        if (input.Length == 0 || input.Contains('\\') || input.Any(char.IsControl)) return null;
        if (Uri.TryCreate(input, UriKind.Absolute, out var uri) && Allowed(uri)) return uri;
        return Uri.TryCreate("http://" + input, UriKind.Absolute, out uri) && uri.IsLoopback && Allowed(uri)
            ? uri : null;
    }

    private async Task Open(bool embedded)
    {
        try
        {
            error.Value = "";
            if (ParseAddress(address.Value.Trim()) is not { } uri)
            {
                error.Value = "Enter a valid HTTP or HTTPS address without credentials.";
                return;
            }
            if (!embedded)
            {
                if (!await UriLauncher.Open(uri, "http", "https"))
                    error.Value = "The browser could not open this address. Check your pop-up settings.";
                return;
            }
            var view = page.Peek() ?? lifetime.Run(CreatePage);
            address.Value = uri.AbsoluteUri;
            view.Navigate(uri);
            page.Value = view;
        }
        catch (Exception ex) { error.Value = ex.Message; }
    }

    private WebPage CreatePage()
    {
        var view = new WebPage(new WebViewOptions { EnableContextMenus = false });
        view.NavigationStarting += request =>
        {
            if (Allowed(request.Uri)) return;
            request.Cancel = true;
            error.Value = "Only HTTP and HTTPS navigation is allowed.";
        };
        view.NavigationCompleted += result =>
        {
            if (Allowed(result.Uri)) address.Value = result.Uri!.AbsoluteUri;
            error.Value = result.IsSuccess ? "" : result.ErrorMessage ?? "The page could not be loaded.";
        };
        view.NewWindowRequested += request =>
        {
            request.Handled = true;
            error.Value = "The preview blocked a new window. Use Open in browser to follow pop-ups.";
        };
        return view;
    }

    public void Dispose() => lifetime.Dispose();
}
