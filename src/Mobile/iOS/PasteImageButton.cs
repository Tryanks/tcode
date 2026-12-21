#if IOS
using CoreGraphics;
using Foundation;
using Fuju;
using ObjCRuntime;
using UIKit;

namespace Tcode;

internal sealed class PasteImageButton(string label, Action<NSItemProvider[]> paste) : Layout
{
    private readonly WindowExtensionSlot<Placement> slot = new();
    private PasteTarget? target;

    protected override Size Arrange(LayoutChildren children, Constraints constraints) =>
        constraints.Constrain(new Size(0, 48));

    protected override void OnMount()
    {
        base.OnMount();
        var host = WindowHost!;
        if (Runtime.GetNSObject<UIWindow>(host.AppWindow.NativeHandle) is not { } window) return;
        target = new PasteTarget(label, providers => host.AppWindow.Post(() =>
        {
            if (IsMounted && target is { Hidden: false }) paste(providers);
        })) { Hidden = true };
        window.AddSubview(target);
        host.SetExtension(slot, new Placement(this));
    }

    protected override void OnUnmount()
    {
        WindowHost?.SetExtension(slot, null);
        target?.RemoveFromSuperview();
        target?.Dispose();
        target = null;
        base.OnUnmount();
    }

    private sealed class Placement(PasteImageButton row) : WindowExtension
    {
        public override void OnBeforePaint()
        {
            if (row.target is not { } control || row.WindowHost is not { } host) return;
            var bounds = row.BoundsInWindow;
            var clip = new Rect(0, 0, host.AppWindow.Size.Width, host.AppWindow.Size.Height);
            for (var node = row.Parent; node != null; node = node.Parent)
                if (node.ClipsContent) clip = clip.Intersect(node.BoundsInWindow);
            bool visible = row.IsEffectivelyVisible && !host.OverlayRoots.IsEmpty &&
                host.OverlayRoots[^1].IsAncestorOrSelf(row) && bounds.Width > 0 && bounds.Height > 0 &&
                clip.Left <= bounds.Left + .5f && clip.Top <= bounds.Top + .5f &&
                clip.Right >= bounds.Right - .5f && clip.Bottom >= bounds.Bottom - .5f;
            control.Hidden = !visible;
            if (visible) control.Frame = new CGRect(bounds.X, bounds.Y, bounds.Width, bounds.Height);
        }
    }

    private sealed class PasteTarget : UIView
    {
        private readonly Action<NSItemProvider[]> receive;
        private readonly UIPasteControl button;

        internal PasteTarget(string label, Action<NSItemProvider[]> receive)
        {
            this.receive = receive;
            PasteConfiguration = new UIPasteConfiguration(typeof(UIImage));
            using var configuration = new UIPasteControlConfiguration();
            button = new UIPasteControl(configuration)
            {
                Target = this, AccessibilityLabel = label, AccessibilityIdentifier = "tcode-paste-image"
            };
            AddSubview(button);
        }

        public override void LayoutSubviews()
        {
            base.LayoutSubviews();
            button.Frame = Bounds;
        }

        public override void Paste(NSItemProvider[] itemProviders)
        {
            MobileDiagnostics.Record("clipboard-authorized");
            receive(itemProviders);
        }
    }
}
#endif
