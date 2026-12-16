#if ANDROID
using Android.App;
using Android.Content;
using Android.Content.PM;
using Android.Graphics;
using Android.Hardware.Camera2;
using Android.Hardware.Camera2.Params;
using Android.Media;
using Android.OS;
using Android.Views;
using Android.Widget;
using ZXing;
using ZXing.Common;
using CameraError = Android.Hardware.Camera2.CameraError;
using SessionConfiguration = Android.Hardware.Camera2.Params.SessionConfiguration;

namespace Tcode;

internal static partial class PairingCamera
{
    private static void Start(long id, string cancel, string hint)
    {
        var context = Application.Context;
        using var intent = new Intent(context, typeof(ScanActivity));
        intent.AddFlags(ActivityFlags.NewTask);
        intent.PutExtra("request", id);
        intent.PutExtra("cancel", cancel);
        intent.PutExtra("hint", hint);
        context.StartActivity(intent);
    }
}

[Activity(Exported = false, ExcludeFromRecents = true, Theme = "@android:style/Theme.Material.NoActionBar")]
public sealed class ScanActivity : Activity, TextureView.ISurfaceTextureListener
{
    private TextureView preview = null!;
    private bool active;
    private bool finished;
    private int epoch;
    private ScanSession? scan;

    protected override void OnCreate(Bundle? state)
    {
        base.OnCreate(state);
        var panel = new FrameLayout(this);
        preview = new TextureView(this) { SurfaceTextureListener = this };
        panel.AddView(preview, new FrameLayout.LayoutParams(-1, -1));
        int Pixels(int dp) => (int)(dp * Resources!.DisplayMetrics!.Density);
        var hint = new TextView(this) { Text = Intent?.GetStringExtra("hint"), Gravity = GravityFlags.Center, TextSize = 18 };
        hint.SetTextColor(Color.White);
        hint.SetBackgroundColor(Color.Argb(160, 0, 0, 0));
        hint.SetPadding(Pixels(16), Pixels(12), Pixels(16), Pixels(12));
        panel.AddView(hint, new FrameLayout.LayoutParams(-1, -2, GravityFlags.Top) { TopMargin = Pixels(50) });
        var cancel = new Button(this) { Text = Intent?.GetStringExtra("cancel") };
        cancel.Click += (_, _) => Done(null, null);
        panel.AddView(cancel, new FrameLayout.LayoutParams(-2, Pixels(52), GravityFlags.Bottom | GravityFlags.CenterHorizontal)
            { BottomMargin = Pixels(48) });
        SetContentView(panel);
        if (PackageManager?.HasSystemFeature(Android.Content.PM.PackageManager.FeatureCameraAny) != true)
            Done(null, "no_camera");
        else if (state == null && CheckSelfPermission(Android.Manifest.Permission.Camera) != Permission.Granted)
            RequestPermissions([Android.Manifest.Permission.Camera], 1);
    }

    public override void OnRequestPermissionsResult(int code, string[] permissions, Permission[] results)
    {
        base.OnRequestPermissionsResult(code, permissions, results);
        if (code != 1) return;
        if (results.FirstOrDefault(Permission.Denied) == Permission.Granted) Open();
        else Done(null, "camera_denied");
    }

    protected override void OnResume()
    {
        base.OnResume();
        active = true;
        Open();
    }

    protected override void OnPause()
    {
        active = false;
        CloseCamera();
        base.OnPause();
    }

    protected override void OnDestroy()
    {
        CloseCamera();
        if (!finished && !IsChangingConfigurations)
            PairingCamera.Complete(Intent?.GetLongExtra("request", 0) ?? 0, null, null);
        base.OnDestroy();
    }

    private void Done(string? link, string? error)
    {
        if (finished) return;
        finished = true;
        CloseCamera();
        PairingCamera.Complete(Intent?.GetLongExtra("request", 0) ?? 0, link, error);
        Finish();
    }

    public void OnSurfaceTextureAvailable(SurfaceTexture surface, int width, int height) => Open();
    public bool OnSurfaceTextureDestroyed(SurfaceTexture surface) { CloseCamera(); return true; }
    public void OnSurfaceTextureSizeChanged(SurfaceTexture surface, int width, int height) => scan?.Resize();
    public void OnSurfaceTextureUpdated(SurfaceTexture surface) { }

    private void CloseCamera()
    {
        ++epoch;
        var previous = scan;
        scan = null;
        previous?.Dispose();
    }

    private void Open()
    {
        if (!active || !preview.IsAvailable || finished || scan != null ||
            CheckSelfPermission(Android.Manifest.Permission.Camera) != Permission.Granted) return;
        try
        {
            using var manager = (CameraManager)GetSystemService(CameraService!)!;
            var ids = manager.GetCameraIdList();
            if (ids.Length == 0) { Done(null, "no_camera"); return; }
            string id = ids.FirstOrDefault(candidate =>
            {
                using var info = manager.GetCameraCharacteristics(candidate);
                return (info.Get(CameraCharacteristics.LensFacing!) as Java.Lang.Integer)?.IntValue() == (int)LensFacing.Back;
            }) ?? ids[0];
            var generation = ++epoch;
            scan = new ScanSession(preview, (link, error) => RunOnUiThread(() =>
            {
                if (generation == epoch) Done(link, error);
            }));
            scan.Open(manager, id);
        }
        catch (Java.Lang.SecurityException) { Done(null, "camera_denied"); }
        catch (Exception) { Done(null, "cannot_open"); }
    }
}

internal sealed class ScanSession(TextureView preview, Action<string?, string?> complete) : IDisposable
{
    private CameraDevice? camera;
    private CameraCaptureSession? capture;
    private ImageReader? frames;
    private Surface? screen;
    private HandlerThread? worker;
    private Handler? decoder;
    private int width, height, orientation;
    private volatile bool closed;

    internal void Open(CameraManager manager, string id)
    {
        using var info = manager.GetCameraCharacteristics(id);
        orientation = (info.Get(CameraCharacteristics.SensorOrientation!) as Java.Lang.Integer)?.IntValue() ?? 90;
        using var map = (StreamConfigurationMap)info.Get(CameraCharacteristics.ScalerStreamConfigurationMap!)!;
        var formats = map.GetOutputSizes((int)ImageFormatType.Yuv420888) ?? [];
        var common = map.GetOutputSizes(Java.Lang.Class.FromType(typeof(SurfaceTexture))) ?? [];
        var size = formats.Where(s => common.Any(t => t.Width == s.Width && t.Height == s.Height))
            .OrderBy(s => Math.Abs(s.Width - 1280) + Math.Abs(s.Height - 720)).First();
        width = size.Width;
        height = size.Height;
        preview.SurfaceTexture!.SetDefaultBufferSize(width, height);
        screen = new Surface(preview.SurfaceTexture);
        Resize();
        worker = new HandlerThread("Tcode QR reader");
        worker.Start();
        decoder = new Handler(worker.Looper!);
        frames = ImageReader.NewInstance(width, height, ImageFormatType.Yuv420888, 3);
        frames.SetOnImageAvailableListener(new Decode(this), decoder);
        manager.OpenCamera(id, preview.Context!.MainExecutor!, new Device(this));
    }

    internal void Resize()
    {
        if (width <= 0 || preview.Width == 0 || preview.Height == 0) return;
        int rotation = 90 * (int)(preview.Display?.Rotation ?? SurfaceOrientation.Rotation0);
        bool swap = (orientation - rotation) % 180 != 0;
        float ratio = swap ? (float)height / width : (float)width / height;
        float scale = ratio * preview.Height / preview.Width;
        using var transform = new Matrix();
        transform.SetScale(Math.Max(1, scale), Math.Max(1, 1 / scale), preview.Width / 2f, preview.Height / 2f);
        transform.PostRotate(-rotation, preview.Width / 2f, preview.Height / 2f);
        preview.SetTransform(transform);
    }

    private sealed class Device(ScanSession owner) : CameraDevice.StateCallback
    {
        public override void OnOpened(CameraDevice camera)
        {
            if (owner.closed) { camera.Close(); return; }
            owner.camera = camera;
            try
            {
                using var screen = new OutputConfiguration(owner.screen!);
                using var analysis = new OutputConfiguration(owner.frames!.Surface!);
                using var config = new SessionConfiguration((int)SessionType.Regular, [screen, analysis],
                    owner.Main, new Capture(owner));
                camera.CreateCaptureSession(config);
            }
            catch (Exception) { owner.Fail(); }
        }

        public override void OnDisconnected(CameraDevice camera) { camera.Close(); owner.Fail(); }
        public override void OnError(CameraDevice camera, CameraError error) { camera.Close(); owner.Fail(); }
    }

    private Java.Util.Concurrent.IExecutor Main => preview.Context!.MainExecutor!;
    private void Fail() { if (!closed) complete(null, "cannot_open"); }

    private sealed class Capture(ScanSession owner) : CameraCaptureSession.StateCallback
    {
        public override void OnConfigured(CameraCaptureSession session)
        {
            if (owner.closed) { session.Close(); return; }
            owner.capture = session;
            try
            {
                using var settings = owner.camera!.CreateCaptureRequest(CameraTemplate.Preview);
                settings.AddTarget(owner.screen!);
                settings.AddTarget(owner.frames!.Surface!);
                settings.Set(CaptureRequest.ControlAfMode!, Java.Lang.Integer.ValueOf((int)ControlAFMode.ContinuousPicture));
                using var request = settings.Build();
                session.SetRepeatingRequest(request, null, null);
            }
            catch (Exception) { owner.Fail(); }
        }

        public override void OnConfigureFailed(CameraCaptureSession session) => owner.Fail();
    }

    private void Found(string value) { if (!closed) complete(value, null); }

    private sealed class Decode(ScanSession owner) : Java.Lang.Object, ImageReader.IOnImageAvailableListener
    {
        private readonly BarcodeReaderGeneric reader = new()
        {
            Options = new DecodingOptions { PossibleFormats = [BarcodeFormat.QR_CODE] }
        };
        private byte[] pixels = [];
        private long last;

        public void OnImageAvailable(ImageReader? source)
        {
            if (source == null || owner.closed) return;
            try
            {
                using var image = source.AcquireLatestImage();
                if (image == null) return;
                try
                {
                    long now = System.Environment.TickCount64;
                    if (now - last < 120) return;
                    last = now;
                    var y = image.GetPlanes()![0];
                    using var buffer = y.Buffer!;
                    int count = buffer.Remaining();
                    if (pixels.Length < count) pixels = new byte[count];
                    buffer.Get(pixels, 0, count);
                    var frame = new PlanarYUVLuminanceSource(pixels, y.RowStride, image.Height, 0, 0,
                        image.Width, image.Height, false);
                    if (reader.Decode(frame)?.Text is { } text && PairLinks.IsInvitation(text)) owner.Found(text);
                }
                finally { image.Close(); }
            }
            catch (Java.Lang.IllegalStateException) when (owner.closed) { }
            catch (Exception) { owner.Fail(); }
        }
    }

    public void Dispose()
    {
        if (closed) return;
        closed = true;
        frames?.SetOnImageAvailableListener(null, null);
        capture?.Close();
        camera?.Close();
        frames?.Close();
        screen?.Release();
        worker?.QuitSafely();
        decoder?.Dispose();
        worker?.Dispose();
    }
}
#endif
