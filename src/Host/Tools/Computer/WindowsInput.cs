using System.Runtime.InteropServices;

namespace Tcode.Host.Computer;

internal sealed unsafe partial class WindowsDesktop
{
    [StructLayout(LayoutKind.Sequential)]
    private struct GuiThread
    {
        public int Size, Flags;
        public nint Active, Focus, Capture, MenuOwner, MoveSize, Caret;
        public WindowRect CaretRect;
    }

    [LibraryImport(User)] private static partial int GetGUIThreadInfo(uint thread, ref GuiThread info);
    [LibraryImport(User)] private static partial int IsChild(nint parent, nint descendant);
    [LibraryImport(User)] private static partial int ScreenToClient(nint window, ref Point point);
    [LibraryImport(User)] private static partial nint ChildWindowFromPointEx(nint parent, Point point, uint flags);
    [LibraryImport(User)] private static partial int PostMessageW(nint window, uint message, nuint wParam, nint lParam);
    [LibraryImport(User)] private static partial uint GetClassLongW(nint window, int index);
    [LibraryImport(User)] private static partial uint MapVirtualKeyW(uint key, uint mapType);

    private static void CheckTarget(WindowRoot root, nint window)
    {
        if (window == 0 || GetWindowThreadProcessId(window, out int pid) == 0 || pid != root.Pid ||
            root.Window != window && IsChild(root.Window, window) == 0) throw DesktopInput.Stale();
    }

    private static nint KeyboardWindow(WindowRoot root, nint target)
    {
        if (target != 0)
        {
            CheckTarget(root, target);
            return target;
        }
        var info = new GuiThread { Size = sizeof(GuiThread) };
        uint thread = GetWindowThreadProcessId(root.Window, out _);
        if (GetGUIThreadInfo(thread, ref info) == 0 || info.Focus == 0) return root.Window;
        CheckTarget(root, info.Focus);
        return info.Focus;
    }

    private static Point Client(nint window, ScreenPoint position)
    {
        var point = new Point((int)Math.Round(position.X), (int)Math.Round(position.Y));
        if (ScreenToClient(window, ref point) == 0) throw DesktopInput.Stale();
        return point;
    }

    private static nint PointParameter(Point point)
    {
        if (point.X is < short.MinValue or > short.MaxValue || point.Y is < short.MinValue or > short.MaxValue)
            throw DesktopInput.Invalid("This point cannot be represented by a window message.");
        return ((ushort)point.Y << 16) | (ushort)point.X;
    }

    private static nint WindowAt(WindowRoot root, ScreenPoint point)
    {
        nint current = root.Window;
        for (int depth = 0; depth < UiNode.MaxDepth; depth++)
        {
            nint child = ChildWindowFromPointEx(current, Client(current, point), 7);
            if (child == 0 || child == current) break;
            CheckTarget(root, child);
            current = child;
        }
        return current;
    }

    internal static uint VirtualKey(string name)
    {
        if (name.Length == 1 && char.IsAsciiLetterOrDigit(name[0])) return char.ToUpperInvariant(name[0]);
        if (name.StartsWith('f') && uint.TryParse(name.AsSpan(1), out var number) && number is >= 1 and <= 24)
            return 0x70 + number - 1;
        return name switch
        {
            "return" or "enter" => 0x0d, "escape" or "esc" => 0x1b, "tab" => 9, "space" => 0x20,
            "delete" or "backspace" => 8, "forward_delete" or "forwarddelete" => 0x2e, "insert" or "help" => 0x2d,
            "home" => 0x24, "end" => 0x23, "pageup" or "page_up" => 0x21, "pagedown" or "page_down" => 0x22,
            "left" or "left_arrow" or "arrowleft" => 0x25, "up" or "up_arrow" or "arrowup" => 0x26, "right" or "right_arrow" or "arrowright" => 0x27,
            "down" or "down_arrow" or "arrowdown" => 0x28, ";" or "semicolon" => 0xba, "=" or "equal" or "plus" => 0xbb,
            "," or "comma" => 0xbc, "-" or "minus" => 0xbd, "." or "period" => 0xbe,
            "/" or "slash" => 0xbf, "`" or "grave" or "backtick" => 0xc0,
            "[" or "left_bracket" or "leftbracket" => 0xdb, "\\" or "backslash" => 0xdc, "]" or "right_bracket" or "rightbracket" => 0xdd,
            "'" or "quote" => 0xde, _ => throw DesktopInput.Invalid($"Unknown key {name}.")
        };
    }

    private static void Post(WindowRoot root, nint window, uint message, nuint argument, nint data)
    {
        CheckTarget(root, window);
        if (PostMessageW(window, message, argument, data) == 0)
            throw new ProtocolException("action_failed", "The window rejected a posted message.");
    }

    private static ActionResult Key(WindowRoot root, nint window, KeyChord chord)
    {
        if (chord.Function) return ActionResult.Failed("The Fn modifier has no Windows virtual-key equivalent.");
        var keys = new List<uint>();
        if (chord.Command) keys.Add(0x5b);
        if (chord.Control) keys.Add(0x11);
        if (chord.Alt) keys.Add(0x12);
        if (chord.Shift) keys.Add(0x10);
        keys.Add(VirtualKey(chord.Key));
        bool sys = chord.Alt && !chord.Control;
        void Send(uint key, bool up)
        {
            uint bits = 1 | (MapVirtualKeyW(key, 0) & 255) << 16;
            if (key is >= 0x21 and <= 0x28 or 0x2d or 0x2e or 0x5b) bits |= 1u << 24;
            if (sys) bits |= 1u << 29;
            if (up) bits |= 3u << 30;
            Post(root, window, (sys ? 0x104u : 0x100u) + (up ? 1u : 0u), key, unchecked((int)bits));
        }
        int held = 0;
        try
        {
            while (held < keys.Count) { Send(keys[held], false); held++; }
        }
        finally { while (held > 0) Send(keys[--held], true); }
        return ActionResult.Posted(keys.Count > 1
            ? "Posted the chord. Applications reading physical modifier state may see only the key."
            : "Posted the key to the target window.", "window_message");
    }

    private static ActionResult Mouse(WindowRoot root, DesktopInput input, CancellationToken cancel)
    {
        if (!input.Point.HasValue) return ActionResult.Failed("The target lacks a clickable frame.");
        var point = input.Point.Value;
        var window = WindowAt(root, point);
        nint hit = PointParameter(Client(window, point));
        (uint down, uint up, uint twice, uint button) = input.Button switch
        {
            "right" => (0x204u, 0x205u, 0x206u, 2u), "middle" => (0x207u, 0x208u, 0x209u, 16u),
            _ => (0x201u, 0x202u, 0x203u, 1u)
        };
        switch (input.Kind)
        {
            case "press" or "click":
                Post(root, window, 0x200, 0, hit);
                bool doubleClick = (GetClassLongW(window, -26) & 8) != 0;
                for (int i = 0; i < input.ClickCount; i++)
                {
                    cancel.ThrowIfCancellationRequested();
                    Post(root, window, doubleClick && (i & 1) != 0 ? twice : down, button, hit);
                    Post(root, window, up, 0, hit);
                }
                break;
            case "scroll":
                nint screen = PointParameter(new((int)Math.Round(point.X), (int)Math.Round(point.Y)));
                static uint Delta(double value) => (uint)(ushort)(short)Math.Clamp(Math.Round(value), short.MinValue, short.MaxValue) << 16;
                if (input.ScrollY != 0) Post(root, window, 0x20a, Delta(input.ScrollY), screen);
                if (input.ScrollX != 0) Post(root, window, 0x20e, Delta(input.ScrollX), screen);
                break;
            case "move_mouse":
                Post(root, window, 0x200, 0, hit);
                break;
            case "drag":
                Post(root, window, 0x200, 0, hit);
                Post(root, window, down, button, hit);
                try
                {
                    foreach (var position in input.Path.AsSpan(1))
                    {
                        cancel.ThrowIfCancellationRequested();
                        hit = PointParameter(Client(window, position));
                        Post(root, window, 0x200, button, hit);
                    }
                }
                finally { Post(root, window, up, 0, hit); }
                break;
            default: throw DesktopInput.Invalid("Unknown mouse action.");
        }
        return ActionResult.Posted("Posted mouse messages to the selected window.", "window_message");
    }

    public ActionResult Perform(WindowRoot root, DesktopInput input, CancellationToken cancel)
    {
        using var dpi = new Dpi();
        Verify(root);
        input.Validate(root);
        cancel.ThrowIfCancellationRequested();
        nint target = 0;
        if (input.Target != null)
        {
            using var automation = new WindowsAutomation(root);
            var result = automation.Act(input, out target);
            if (result != null) return result;
        }
        cancel.ThrowIfCancellationRequested();
        Verify(root);
        if (input.Kind is "set_text" or "type_text" or "keypress")
        {
            var window = KeyboardWindow(root, target);
            if (input.Chord is { } chord) return Key(root, window, chord);
            if (input.Kind == "set_text")
            {
                if (target == 0 || input.Target?.Role is not ("text_field" or "text_area"))
                    return ActionResult.Failed("The target does not support replacing its value.");
                Post(root, window, 0xb1, 0, -1);
            }
            foreach (char value in input.Value.ReplaceLineEndings("\r"))
            {
                cancel.ThrowIfCancellationRequested();
                Post(root, window, 0x102, value, 1);
            }
            return ActionResult.Posted("Posted text as UTF-16 characters to the target window.", "window_message");
        }
        return Mouse(root, input, cancel);
    }
}
