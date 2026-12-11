#if TCODE_DESKTOP && !TCODE_WINDOWS && !TCODE_MACOS
using Fuju;
using Fuju.Accessibility;
using Fuju.Graphics;
using Fuju.Platform;

namespace Tcode;

internal class LinuxTextWindow(IPlatformWindow inner, LinuxTextSystem text) : IPlatformWindow, IWindowFeatureTarget, IPlatformFilePicker, IPlatformDragDrop
{
    internal IPlatformWindow Inner => inner;
    private LinuxTextRenderer? renderer;
    public IRenderer Renderer => renderer ??= new LinuxTextRenderer(inner.Renderer, text);
    public void Dispose() => inner.Dispose();

    public Size Size => inner.Size;
    public float Scale => inner.Scale;
    public PixelSize PixelSize => inner.PixelSize;
    public IPaintSink? PaintSink => inner.PaintSink;
    public nint NativeHandle => inner.NativeHandle;
    public TimeSpan? FrameClockNow => inner.FrameClockNow;
    public bool IsFocused => inner.IsFocused;
    public WindowState State => inner.State;
    public Point Position => inner.Position;
    public Rect SystemTitleBarControls => inner.SystemTitleBarControls;
    public Edges SafeAreaInsets => inner.SafeAreaInsets;
    public Edges KeyboardInsets => inner.KeyboardInsets;
    public void RequestFrame() => inner.RequestFrame();
    public void RequestFrameAfter(TimeSpan delay) => inner.RequestFrameAfter(delay);
    public void PerformLongPressFeedback() => inner.PerformLongPressFeedback();
    public void SetFrameRateHint(FrameRateCategory category, float framesPerSecond) => inner.SetFrameRateHint(category, framesPerSecond);
    public void Close() => inner.Close();
    public void SetCursor(CursorShape cursor) => inner.SetCursor(cursor);
    public void SetTextInput(in TextInputState state) => inner.SetTextInput(in state);
    public void ShowSoftKeyboard() => inner.ShowSoftKeyboard();
    public bool InterpretKey() => inner.InterpretKey();
    public IPlatformPopup? CreatePopup(in PopupRequest request, IWindowEvents events) =>
        inner.CreatePopup(request, events) is { } popup ? new LinuxTextPopup(popup, text) : null;
    public IPlatformAccessibility? ConnectAccessibility(AccessibilityTree tree) => inner.ConnectAccessibility(tree);
    public void SetState(WindowState state) => inner.SetState(state);
    public void SetAlwaysOnTop(bool alwaysOnTop) => inner.SetAlwaysOnTop(alwaysOnTop);
    public void SetVisible(bool visible) => inner.SetVisible(visible);
    public void Activate() => inner.Activate();
    public void SetSizeLimits(Size minimum, Size maximum) => inner.SetSizeLimits(minimum, maximum);
    public void SetContentSize(Size size) => inner.SetContentSize(size);
    public void SetPosition(Point position) => inner.SetPosition(position);
    public void SetTitle(string title) => inner.SetTitle(title);
    public void SetBackdrop(in Backdrop backdrop) => inner.SetBackdrop(in backdrop);
    public void SetWindowButtonsOffset(Point offset) => inner.SetWindowButtonsOffset(offset);
    public void SetAppearance(bool isDark) => inner.SetAppearance(isDark);
    public MaterialSupport GetMaterialSupport(in Backdrop backdrop) => inner.GetMaterialSupport(in backdrop);
    public void SetMaterial(in MaterialRequest request) => inner.SetMaterial(in request);

    public void UseCustomTitleBar() => ((IWindowFeatureTarget)inner).UseCustomTitleBar();
    public void UseBackdrop(in Backdrop backdrop) => ((IWindowFeatureTarget)inner).UseBackdrop(in backdrop);
    public void UseSizeLimits(Size minimum, Size maximum) => ((IWindowFeatureTarget)inner).UseSizeLimits(minimum, maximum);
    public void UsePosition(Point position) => ((IWindowFeatureTarget)inner).UsePosition(position);
    public void UseAlwaysOnTop() => ((IWindowFeatureTarget)inner).UseAlwaysOnTop();
    public void UsePlacementKey(string key) => ((IWindowFeatureTarget)inner).UsePlacementKey(key);
    public void UseState(WindowState state) => ((IWindowFeatureTarget)inner).UseState(state);
    public void UseWindowButtonsOffset(Point offset) => ((IWindowFeatureTarget)inner).UseWindowButtonsOffset(offset);
    public void UseHidden() => ((IWindowFeatureTarget)inner).UseHidden();

    public bool SupportsFilePicker(FilePickerKind kind) => ((IPlatformFilePicker)inner).SupportsFilePicker(kind);
    public Task<StorageItem[]?> PickAsync(FilePickerRequest request, CancellationToken cancellationToken) => ((IPlatformFilePicker)inner).PickAsync(request, cancellationToken);
    public Task<FileItem?> SaveAsync(FilePickerRequest request, Func<Stream, CancellationToken, Task> write, CancellationToken cancellationToken) => ((IPlatformFilePicker)inner).SaveAsync(request, write, cancellationToken);

    public float DragThreshold => ((IPlatformDragDrop)inner).DragThreshold;
    public void EnableDrop(IDropEvents events) => ((IPlatformDragDrop)inner).EnableDrop(events);
    public void AddDropFormats(ReadOnlySpan<DataFormat> formats) => ((IPlatformDragDrop)inner).AddDropFormats(formats);
    public bool EnableDragGesture(Action<Point> start) => ((IPlatformDragDrop)inner).EnableDragGesture(start);
    public void BeginDrag(IPlatformDragSource source, in DragImage image) => ((IPlatformDragDrop)inner).BeginDrag(source, in image);
}
internal sealed class LinuxTextPopup(IPlatformPopup popup, LinuxTextSystem text) : LinuxTextWindow(popup, text), IPlatformPopup
{
    public PopupPlacement Placement => popup.Placement;
    public void Place(in PopupRequest request) => popup.Place(in request);
}
#endif
