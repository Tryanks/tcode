using System.Runtime.InteropServices;
using System.Text;
using Fuju;
using Fuju.Input;
using Fuju.Platform;
using static Fuju.UI;

namespace Tcode;

/// <summary>Owns one nested WebKit surface on the same Wayland connection as the Fuju window.</summary>
internal sealed class WaylandPreviewBridge : IDisposable
{
    private const string Library = "tcode_wayland_preview";
    private static bool loaded;
    internal ulong Id { get; private set; }
    internal float Scale { get; private set; } = 1;
    private WaylandPreviewBridge(ulong id) => Id = id;

    [StructLayout(LayoutKind.Sequential)]
    internal struct Event
    {
        internal int Kind, X, Y, Width, Height;
        internal nint Text;
        internal ulong Request;
    }

    [DllImport(Library)] private static extern ulong tcode_wl_open(nint parentSurface);
    [DllImport(Library)] private static extern void tcode_wl_close(ulong id);
    [DllImport(Library)] private static extern void tcode_wl_leave();
    [DllImport(Library)] private static extern void tcode_wl_place(ulong id, int x, int y, int width, int height,
        int scale120, int visible, int cropX, int cropY, int cropWidth, int cropHeight);
    [DllImport(Library)] private static extern int tcode_wl_poll(ulong id, out Event message);
    [DllImport(Library)] private static extern void tcode_wl_focus(ulong id, int focus);
    [DllImport(Library)] private static extern void tcode_wl_key(ulong id, uint evdev, int pressed);
    [DllImport(Library)] private static extern int tcode_wl_keycode([MarshalAs(UnmanagedType.LPUTF8Str)] string label, out int shift);
    [DllImport(Library)] private static extern void tcode_wl_commit(ulong id, [MarshalAs(UnmanagedType.LPUTF8Str)] string text);
    [DllImport(Library)] private static extern void tcode_wl_preedit(ulong id, [MarshalAs(UnmanagedType.LPUTF8Str)] string text, int start, int end);
    [DllImport(Library)] private static extern void tcode_wl_paste(ulong request, [MarshalAs(UnmanagedType.LPUTF8Str)] string? text);
    [DllImport(Library)] private static extern void tcode_wl_offer_clipboard();

    internal static WaylandPreviewBridge? Open(nint surface)
    {
        ulong id = tcode_wl_open(surface);
        loaded = true;
        return id == 0 ? null : new(id);
    }

    internal void Place(Rect document, Rect clip, float scale, bool visible)
    {
        if (Id == 0) return;
        Scale = scale;
        static int Round(float value) => (int)MathF.Round(value);
        tcode_wl_place(Id, Round(document.X), Round(document.Y), Round(document.Width), Round(document.Height),
            Math.Max(1, Round(scale * 120)), visible ? 1 : 0, Round(clip.X - document.X), Round(clip.Y - document.Y),
            Round(clip.Width), Round(clip.Height));
    }

    internal bool Poll(out Event message) => tcode_wl_poll(Id, out message) != 0;
    internal void Focus(bool value) => tcode_wl_focus(Id, value ? 1 : 0);
    internal void Key(uint code, bool pressed) => tcode_wl_key(Id, code, pressed ? 1 : 0);
    internal static int Keycode(string label, out int shift) => tcode_wl_keycode(label, out shift);
    internal void Commit(string text) => tcode_wl_commit(Id, text);
    internal void Compose(string text, int start, int end) => tcode_wl_preedit(Id, text, start, end);
    internal static void OfferClipboard() => tcode_wl_offer_clipboard();
    internal static void Paste(ulong request, string? text) => tcode_wl_paste(request, text);

    public void Dispose()
    {
        if (Id == 0) return;
        tcode_wl_close(Id);
        Id = 0;
    }

    internal static void Leave()
    {
        if (!loaded) return;
        tcode_wl_leave();
        loaded = false;
    }
}

/// <summary>Forwards the focused native page's keyboard, IME and clipboard across the nested seat.</summary>
internal sealed class WaylandPreviewInput : Component, ITextInputTarget
{
    private readonly AppWindow window;
    private WaylandPreviewBridge? bridge;
    private readonly Dictionary<KeyCode, uint> held = [];
    private KeyModifiers modifiers;
    private Rect caret;
    private bool composition;
    private bool focused;

    internal WaylandPreviewInput(AppWindow window)
    {
        this.window = window;
        IsVisible = false;
        this.Focusable().OnFocusChanged(FocusChanged).OnKeyDown(e => SendKey(e, true)).OnKeyUp(e => SendKey(e, false));
    }

    protected override Node Build() => Stack().Grow();

    internal void Attach(WaylandPreviewBridge view) => bridge = view;

    internal void SetPageVisible(bool visible)
    {
        if (!visible && focused) FocusChanged(false);
        IsVisible = visible && bridge != null;
    }

    internal void Detach()
    {
        SetPageVisible(false);
        bridge = null;
    }

    internal void Poll()
    {
        if (bridge is not { } view) return;
        // This is a UI-thread pump. Bound one pass so a busy page cannot monopolize Fuju's frame.
        for (int i = 0; i < 64 && view.Poll(out var message); i++)
        {
            switch (message.Kind)
            {
                case 1:
                    if (IsEffectivelyVisible) Focus();
                    break;
                case 2:
                    caret = new Rect(message.X / view.Scale, message.Y / view.Scale, message.Width / view.Scale, message.Height / view.Scale);
                    InvalidatePaint();
                    break;
                case 3:
                    caret = default;
                    InvalidatePaint();
                    break;
                case 4:
                    if (window.Clipboard is {} clipboard && Marshal.PtrToStringUTF8(message.Text) is {} text)
                        _ = clipboard.SetTextAsync(text);
                    break;
                case 5:
                    _ = AnswerPaste(view, message.Request);
                    break;
            }
        }
    }

    private async Task AnswerPaste(WaylandPreviewBridge source, ulong request)
    {
        string? text = null;
        try { if (window.Clipboard is {} clipboard) text = await clipboard.GetTextAsync(Unmounted); }
        catch (Exception error) when (error is IOException or OperationCanceledException) { }
        if (bridge == source && source.Id != 0) WaylandPreviewBridge.Paste(request, text);
    }

    private void FocusChanged(bool value)
    {
        if (bridge is not {} view || focused == value) return;
        focused = value;
        if (!value)
        {
            foreach (uint key in held.Values) view.Key(key, false);
            held.Clear();
            SyncModifiers(view, KeyModifiers.None);
            if (composition) OnCompositionEnd();
        }
        view.Focus(value);
    }

    private void SendKey(KeyEventArgs e, bool down)
    {
        if (bridge is not {} view || !focused) return;
        if (!down)
        {
            if (held.Remove(e.Code, out uint code)) { view.Key(code, false); e.Handled = true; }
            SyncModifiers(view, e.Modifiers);
            return;
        }
        if (composition || e.Key.Named is NamedKey.Dead or NamedKey.Process) return;
        string label = e.Key.IsCharacter ? char.ConvertFromUtf32(e.Key.CodePoint) : e.Key.Named switch
        {
            NamedKey.ArrowLeft => "left", NamedKey.ArrowRight => "right", NamedKey.ArrowUp => "up",
            NamedKey.ArrowDown => "down", NamedKey.ContextMenu => "menu", _ => e.Key.Named.ToString().ToLowerInvariant()
        };
        int evdev = WaylandPreviewBridge.Keycode(label, out var needsShift);
        SyncModifiers(view, needsShift != 0 ? e.Modifiers | KeyModifiers.Shift : e.Modifiers);
        if (evdev == 0) return; // Let the input method deliver text that has no evdev key on the nested keymap.
        bool pasting = (e.Modifiers.HasFlag(KeyModifiers.Control) && label.Equals("v", StringComparison.OrdinalIgnoreCase)) ||
            (e.Modifiers.HasFlag(KeyModifiers.Shift) && e.Key.Named == NamedKey.Insert);
        if (pasting) WaylandPreviewBridge.OfferClipboard();
        if (held.TryGetValue(e.Code, out uint prior)) view.Key(prior, false);
        held[e.Code] = (uint)evdev;
        view.Key((uint)evdev, true);
        e.Handled = true;
    }

    private void SyncModifiers(WaylandPreviewBridge view, KeyModifiers current)
    {
        void Set(KeyModifiers flag, uint code)
        {
            if ((modifiers & flag) != (current & flag)) view.Key(code, (current & flag) != 0);
        }
        Set(KeyModifiers.Shift, 42);
        Set(KeyModifiers.Control, 29);
        Set(KeyModifiers.Alt, 56);
        Set(KeyModifiers.Meta, 125);
        modifiers = current;
    }

    public TextInputPurpose Purpose => TextInputPurpose.Text;
    public Rect CaretBounds => caret;
    public void OnTextInput(ReadOnlySpan<char> text)
    {
        if (text.IsEmpty) return;
        bridge?.Commit(text.ToString());
        composition = false;
    }
    public void OnCompositionStart() => composition = true;
    public void OnCompositionUpdate(ReadOnlySpan<char> text, int selectionStart, int selectionLength)
    {
        composition = !text.IsEmpty;
        int start = Math.Clamp(selectionStart, 0, text.Length);
        int end = Math.Clamp(selectionLength, 0, text.Length - start) + start;
        bridge?.Compose(text.ToString(), Utf8Offset(text, start), Utf8Offset(text, end));
    }
    private static int Utf8Offset(ReadOnlySpan<char> text, int offset)
    {
        // Wayland text-input-v3 counts bytes. Advance partial UTF-16 surrogate pairs to the
        // end of their scalar, as the original input handler does for composition selections.
        if (offset > 0 && offset < text.Length && char.IsSurrogatePair(text[offset - 1], text[offset])) offset++;
        return Encoding.UTF8.GetByteCount(text[..offset]);
    }
    public void OnCompositionEnd()
    {
        if (composition) bridge?.Compose("", -1, -1);
        composition = false;
    }
}
