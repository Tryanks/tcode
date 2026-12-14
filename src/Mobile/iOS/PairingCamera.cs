#if IOS
using AVFoundation;
using CoreFoundation;
using CoreGraphics;
using Foundation;
using UIKit;

namespace Tcode;

internal static partial class PairingCamera
{
    private static void Start(long id, string cancel, string hint) =>
        DispatchQueue.MainQueue.DispatchAsync(() => _ = PresentAsync(id, cancel, hint));

    private static async Task PresentAsync(long id, string cancel, string hint)
    {
        try
        {
            var camera = AVCaptureDevice.GetDefaultDevice(AVMediaTypes.Video);
            if (camera == null) { Complete(id, null, "no_camera"); return; }
            if (!await AVCaptureDevice.RequestAccessForMediaTypeAsync(AVAuthorizationMediaType.Video))
            {
                Complete(id, null, "camera_denied");
                return;
            }
            var scene = UIApplication.SharedApplication.ConnectedScenes.OfType<UIWindowScene>()
                .FirstOrDefault(s => s.ActivationState == UISceneActivationState.ForegroundActive);
            var controller = scene?.Windows.FirstOrDefault(window => window.IsKeyWindow)?.RootViewController;
            while (controller?.PresentedViewController is { } next) controller = next;
            if (controller == null) { Complete(id, null, "cannot_open"); return; }
            var scanner = new Scanner(id, cancel, hint);
            scanner.Configure(camera);
            await controller.PresentViewControllerAsync(scanner, true);
        }
        catch (Exception) { Complete(id, null, "cannot_open"); }
    }

    private sealed class Scanner(long id, string cancel, string hint) : UIViewController
    {
        private readonly AVCaptureSession session = new();
        private readonly DispatchQueue cameraQueue = new("com.tryanks.tcode.pairing");
        private readonly UILabel instruction = new()
        {
            Text = hint, TextColor = UIColor.White, TextAlignment = UITextAlignment.Center,
            Lines = 0, BackgroundColor = UIColor.Black.ColorWithAlpha(0.6f)
        };
        private readonly UIButton close = new(UIButtonType.System);
        private AVCaptureVideoPreviewLayer preview = null!;
        private CodeReader? reader;
        private bool finished;

        internal void Configure(AVCaptureDevice camera)
        {
            ModalPresentationStyle = UIModalPresentationStyle.FullScreen;
            var input = AVCaptureDeviceInput.FromDevice(camera, out _);
            var output = new AVCaptureMetadataOutput();
            if (input == null || !session.CanAddInput(input)) throw new IOException();
            session.AddInput(input);
            if (!session.CanAddOutput(output)) throw new IOException();
            session.AddOutput(output);
            reader = new CodeReader(this);
            output.SetDelegate(reader, DispatchQueue.MainQueue);
            output.MetadataObjectTypes = AVMetadataObjectType.QRCode;
            preview = new AVCaptureVideoPreviewLayer(session) { VideoGravity = AVLayerVideoGravity.ResizeAspectFill };
        }

        public override void ViewDidLoad()
        {
            base.ViewDidLoad();
            View!.BackgroundColor = UIColor.Black;
            View.Layer.AddSublayer(preview);
            View.AddSubviews(instruction, close);
            close.SetTitle(cancel, UIControlState.Normal);
            close.SetTitleColor(UIColor.White, UIControlState.Normal);
            close.BackgroundColor = UIColor.Black.ColorWithAlpha(0.62f);
            close.Layer.CornerRadius = 16;
            close.TouchUpInside += (_, _) => Finish(null);
        }

        public override void ViewDidLayoutSubviews()
        {
            base.ViewDidLayoutSubviews();
            var bounds = View!.Bounds;
            var inset = View.SafeAreaInsets;
            preview.Frame = bounds;
            var width = bounds.Width - inset.Left - inset.Right - 32;
            var fit = instruction.SizeThatFits(new CGSize(width, bounds.Height / 3));
            instruction.Frame = new CGRect(inset.Left + 16, inset.Top + 32, width, fit.Height + 24);
            close.Frame = new CGRect((bounds.Width - 160) / 2, bounds.Height - inset.Bottom - 76, 160, 48);
        }

        public override void ViewDidAppear(bool animated)
        {
            base.ViewDidAppear(animated);
            cameraQueue.DispatchAsync(session.StartRunning);
        }

        public override void ViewDidDisappear(bool animated)
        {
            base.ViewDidDisappear(animated);
            cameraQueue.DispatchAsync(session.StopRunning);
            if (!finished && (IsBeingDismissed || PresentingViewController == null))
                Complete(id, null, null);
        }

        internal void Finish(string? text)
        {
            if (finished) return;
            finished = true;
            DismissViewController(true, () => Complete(id, text, null));
        }
    }

    private sealed class CodeReader(Scanner scanner) : AVCaptureMetadataOutputObjectsDelegate
    {
        public override void DidOutputMetadataObjects(AVCaptureMetadataOutput captureOutput,
            AVMetadataObject[] metadataObjects, AVCaptureConnection connection)
        {
            foreach (var code in metadataObjects.OfType<AVMetadataMachineReadableCodeObject>())
                if (PairLinks.IsInvitation(code.StringValue)) { scanner.Finish(code.StringValue); return; }
        }
    }
}
#endif
