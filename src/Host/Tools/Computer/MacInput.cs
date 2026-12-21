using System.Runtime.InteropServices;

namespace Tcode.Host.Computer;

internal sealed unsafe partial class MacDesktop
{
    [LibraryImport(Graphics)] private static partial nint CGEventCreateMouseEvent(nint source, uint kind, Point point, uint button);
    [LibraryImport(Graphics)] private static partial nint CGEventCreateKeyboardEvent(nint source, ushort key, byte down);
    [LibraryImport(Graphics)] private static partial nint CGEventCreateScrollWheelEvent2(nint source, uint units, uint count,
        int vertical, int horizontal, int depth);
    [LibraryImport(Graphics)] private static partial void CGEventSetFlags(nint input, ulong flags);
    [LibraryImport(Graphics)] private static partial void CGEventSetLocation(nint input, Point point);
    [LibraryImport(Graphics)] private static partial void CGEventSetIntegerValueField(nint input, uint field, long value);
    [LibraryImport(Graphics)] private static partial void CGEventKeyboardSetUnicodeString(nint input, nuint length, char* text);
    [LibraryImport(Graphics)] private static partial void CGEventPostToPid(int pid, nint input);

    internal static ushort KeyCode(string key) => key switch
    {
        "a" => 0x00, "b" => 0x0b, "c" => 0x08, "d" => 0x02, "e" => 0x0e, "f" => 0x03,
        "g" => 0x05, "h" => 0x04, "i" => 0x22, "j" => 0x26, "k" => 0x28, "l" => 0x25,
        "m" => 0x2e, "n" => 0x2d, "o" => 0x1f, "p" => 0x23, "q" => 0x0c, "r" => 0x0f,
        "s" => 0x01, "t" => 0x11, "u" => 0x20, "v" => 0x09, "w" => 0x0d, "x" => 0x07,
        "y" => 0x10, "z" => 0x06, "0" => 0x1d, "1" => 0x12, "2" => 0x13, "3" => 0x14,
        "4" => 0x15, "5" => 0x17, "6" => 0x16, "7" => 0x1a, "8" => 0x1c, "9" => 0x19,
        "=" or "equal" or "plus" => 0x18, "-" or "minus" => 0x1b,
        "]" or "right_bracket" => 0x1e, "[" or "left_bracket" => 0x21,
        "enter" or "return" => 0x24, "'" or "quote" => 0x27, ";" or "semicolon" => 0x29,
        "\\" or "backslash" => 0x2a, "," or "comma" => 0x2b, "/" or "slash" => 0x2c,
        "." or "period" => 0x2f, "tab" => 0x30, "space" => 0x31, "`" or "grave" => 0x32,
        "delete" or "backspace" => 0x33, "escape" or "esc" => 0x35, "help" or "insert" => 0x72,
        "home" => 0x73, "page_up" or "pageup" => 0x74, "forward_delete" => 0x75, "end" => 0x77,
        "page_down" or "pagedown" => 0x79, "left" or "left_arrow" => 0x7b, "right" or "right_arrow" => 0x7c,
        "down" or "down_arrow" => 0x7d, "up" or "up_arrow" => 0x7e,
        "f1" => 0x7a, "f2" => 0x78, "f3" => 0x63, "f4" => 0x76, "f5" => 0x60,
        "f6" => 0x61, "f7" => 0x62, "f8" => 0x64, "f9" => 0x65, "f10" => 0x6d,
        "f11" => 0x67, "f12" => 0x6f, "f13" => 0x69, "f14" => 0x6b, "f15" => 0x71,
        "f16" => 0x6a, "f17" => 0x40, "f18" => 0x4f, "f19" => 0x50, "f20" => 0x5a,
        _ => throw DesktopInput.Invalid($"Unknown key {key}.")
    };

    private static ulong Flags(KeyChord chord) =>
        (chord.Function ? 1ul << 23 : 0) | (chord.Command ? 1ul << 20 : 0) | (chord.Control ? 1ul << 18 : 0) |
        (chord.Alt ? 1ul << 19 : 0) | (chord.Shift ? 1ul << 17 : 0);

    private static void SendKey(WindowRoot window, ushort key, ulong flags, ReadOnlySpan<char> characters)
    {
        using var down = new Owned(CGEventCreateKeyboardEvent(0, key, 1));
        using var up = new Owned(CGEventCreateKeyboardEvent(0, key, 0));
        if (down.Handle == 0 || up.Handle == 0) throw DesktopInput.Invalid("Could not create key events.");
        foreach (var item in new[] { down, up })
        {
            CGEventSetFlags(item.Handle, flags);
            if (!characters.IsEmpty)
                fixed (char* text = characters) CGEventKeyboardSetUnicodeString(item.Handle, (nuint)characters.Length, text);
            CGEventPostToPid(window.Pid, item.Handle);
        }
    }

    private static ActionResult Keyboard(WindowRoot root, DesktopInput input, CancellationToken cancel)
    {
        using var app = new Owned(AXUIElementCreateApplication(root.Pid));
        if (app.Handle == 0) throw DesktopInput.Stale();
        using var expected = RequiredWindow(root);
        using var focusedWindow = Attribute(app.Handle, "AXFocusedWindow");
        using var field = Attribute(app.Handle, "AXFocusedUIElement");
        if (focusedWindow.Handle == 0 || CFEqual(expected.Handle, focusedWindow.Handle) == 0)
            return ActionResult.Failed("The selected window does not own its application's keyboard focus.");
        if (field.Handle != 0 && Field(field.Handle, "AXSubrole") == "AXSecureTextField")
            return ActionResult.Failed("The focused element is protected.");
        if (input.Target != null)
        {
            using var requested = Target(expected.Handle, input);
            if (field.Handle == 0 || CFEqual(requested.Handle, field.Handle) == 0)
                return ActionResult.Failed("The selected element does not own keyboard focus.");
        }
        if (input.Chord is { } chord) SendKey(root, KeyCode(chord.Key), Flags(chord), []);
        else
        {
            if (input.Kind == "set_text")
            {
                if (input.Target?.Role is not ("text_field" or "text_area" or "search_field"))
                    return ActionResult.Failed("Accessibility refused to set the element's value.");
                SendKey(root, KeyCode("a"), 1ul << 20, []);
                if (input.Value.Length == 0) SendKey(root, KeyCode("delete"), 0, []);
            }
            var remaining = input.Value.AsSpan();
            while (!remaining.IsEmpty)
            {
                cancel.ThrowIfCancellationRequested();
                int count = Math.Min(remaining.Length, 20);
                if (count < remaining.Length && char.IsHighSurrogate(remaining[count - 1])) count--;
                SendKey(root, 0, 0, remaining[..count]);
                remaining = remaining[count..];
            }
        }
        return ActionResult.Posted("Posted keyboard events to the target application.", "background_pid");
    }

    private static void Pointer(WindowRoot root, nint item, ScreenPoint position)
    {
        CGEventSetLocation(item, new(position.X, position.Y));
        CGEventSetIntegerValueField(item, 91, root.Window);
        CGEventSetIntegerValueField(item, 92, root.Window);
        CGEventPostToPid(root.Pid, item);
    }

    private static ActionResult Mouse(WindowRoot root, DesktopInput input, CancellationToken cancel)
    {
        if (!input.Point.HasValue) return ActionResult.Failed("This element does not expose a clickable point.");
        var point = input.Point.Value;
        (uint down, uint up, uint drag, uint button) = input.Button switch
        {
            "right" => (3u, 4u, 7u, 1u), "middle" => (25u, 26u, 27u, 2u), _ => (1u, 2u, 6u, 0u)
        };
        void SendEvent(uint type, ScreenPoint position, int count = 1)
        {
            using var item = new Owned(CGEventCreateMouseEvent(0, type, new(position.X, position.Y), button));
            if (item.Handle == 0) throw DesktopInput.Invalid("Could not create a mouse event.");
            CGEventSetIntegerValueField(item.Handle, 1, count);
            Pointer(root, item.Handle, position);
        }
        switch (input.Kind)
        {
            case "move_mouse":
                SendEvent(5, point);
                break;
            case "click" or "press":
                for (int i = 1; i <= input.ClickCount; i++)
                {
                    cancel.ThrowIfCancellationRequested();
                    SendEvent(down, point, i);
                    SendEvent(up, point, i);
                }
                break;
            case "drag":
                SendEvent(down, point);
                try
                {
                    foreach (var step in input.Path.AsSpan(1))
                    {
                        cancel.ThrowIfCancellationRequested();
                        point = step;
                        SendEvent(drag, point);
                    }
                }
                finally { SendEvent(up, point); }
                break;
            case "scroll":
                using (var item = new Owned(CGEventCreateScrollWheelEvent2(0, 0, 2,
                    (int)Math.Round(input.ScrollY), (int)Math.Round(input.ScrollX), 0)))
                {
                    if (item.Handle == 0) throw DesktopInput.Invalid("Could not create a scroll event.");
                    Pointer(root, item.Handle, point);
                }
                break;
            default: throw DesktopInput.Invalid("Unknown mouse action.");
        }
        return ActionResult.Posted("Posted pointer events to the target application.", "background_pid");
    }

    public ActionResult Perform(WindowRoot root, DesktopInput input, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        Verify(root);
        input.Validate(root);
        if (Semantic(root, input) is { } result) return result;
        cancel.ThrowIfCancellationRequested();
        return input.Kind is "set_text" or "type_text" or "keypress" ? Keyboard(root, input, cancel) : Mouse(root, input, cancel);
    }
}
