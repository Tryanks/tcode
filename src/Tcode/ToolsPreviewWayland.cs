#if TCODE_WPE
using Fuju;
using Fuju.WebView;
using Fuju.WebView.Linux;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private readonly Signal<WaylandPreview[]> hiddenPages = new([]);

    private Node HiddenPages() =>
        For(() => hiddenPages.Value, page => page, page => page.Content().Visible(false));

    private void HidePage(WaylandPreview surface) =>
        hiddenPages.Value = [.. hiddenPages.Value, surface];

    private void RemoveHiddenPage(PreviewPage owner)
    {
        if (owner.Surface is WaylandPreview page && hiddenPages.Value.Contains(page))
            hiddenPages.Value = hiddenPages.Value.Where(p => p != page).ToArray();
    }

    internal sealed class WaylandPreview : LinuxWebKit, IPreviewSurface
    {
        private readonly Signal<Size> size = new(new Size(1, 1));
        private readonly Signal<bool> shown = new(false);
        private readonly WebPage page;
        private nint handle;

        private WaylandPreview(Uri? proxy, string bootstrap)
        {
            var network = new PreviewNetwork(proxy, view =>
            {
                AddDocumentAgent(view, bootstrap);
                handle = view;
            });
            page = network.CreatePage();
            page.NavigationStarting += _ => Failure = null;
            page.NavigationCompleted += result =>
                Failure = result.IsSuccess ? null : result.ErrorMessage ?? "The web page failed to load.";
        }

        internal static WaylandPreview? Open(Uri? proxy, string bootstrap) =>
            WebViewBackends.Resolve(WebViewBackendKind.WpeWebKit) == null ? null : new(proxy, bootstrap);

        internal Node Content() => Stack(WebViewUI.WebView(page)
            .Width(() => size.Value.Width).Height(() => size.Value.Height)
            .Visible(() => shown.Value)).Clip().Grow();

        protected override nint View => page.Backend == WebViewBackendKind.WpeWebKit && handle != 0
            ? handle : throw new InvalidOperationException("The WPE page is unavailable.");

        public void Move(Rect rect, float scale, float windowHeight) => size.Value = new Size(rect.Width, rect.Height);
        public void SetVisible(bool visible)
        {
            shown.Value = visible;
            page.Instance?.SetVisible(visible);
        }

        public void Navigate(string address) => page.Navigate(address);
        public string? Address => page.Uri?.AbsoluteUri;
        public void Back() => page.GoBack();
        public void Forward() => page.GoForward();
        public void Reload() => page.Reload();
        public void Stop() => page.Stop();
        public void Pump() => _ = View;

        public void Dispose()
        {
            handle = 0;
            page.Dispose();
        }
    }
}
#endif
