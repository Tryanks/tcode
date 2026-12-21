using System.Text;
using Fuju;
using Fuju.Platform;

namespace Tcode;

internal readonly record struct TerminalInput(int Modes, int Keyboard = 0, int? OtherKeys = null)
{
    private const int ApplicationCursor = 1 << 1, MouseClick = 1 << 3, BracketedPaste = 1 << 4,
        SgrMouse = 1 << 5, MouseMotion = 1 << 6, FocusEvents = 1 << 11, AlternateScreen = 1 << 12,
        MouseDrag = 1 << 13, Utf8Mouse = 1 << 14, AlternateScroll = 1 << 15, MouseX10 = 1 << 23;
    private const int Disambiguate = 1, Events = 2, AlternateKeys = 4, AllKeys = 8, AssociatedText = 16;
    private const KeyModifiers Active = KeyModifiers.Shift | KeyModifiers.Alt | KeyModifiers.Control | KeyModifiers.Meta;
    private const string Esc = "\u001b", Csi = Esc + "[";
    private static readonly int[] Functions = [15, 17, 18, 19, 20, 21, 23, 24, 25, 26, 28, 29, 31, 32, 33, 34];

    public bool CursorVisible => (Modes & 1) != 0;
    public bool ReportsFocus => (Modes & FocusEvents) != 0;
    public bool ScrollSendsArrows => (Modes & (AlternateScreen | AlternateScroll)) == (AlternateScreen | AlternateScroll);
    public bool ReportsMouse(KeyModifiers modifiers) =>
        (Modes & (MouseClick | MouseMotion | MouseDrag | MouseX10)) != 0 && !modifiers.HasFlag(KeyModifiers.Shift);

    public string Paste(string value) => (Modes & BracketedPaste) != 0
        ? Csi + "200~" + value.Replace(Esc, "") + Csi + "201~"
        : value.Replace("\r\n", "\r").Replace('\n', '\r');

    public static string QuotePaths(IEnumerable<string> paths)
        => string.Join(' ', paths.Select(path => "'" + path.Replace("'", "'\\''") + "'"));

    public static bool CopyOrPaste(Key key, KeyModifiers modifiers, bool apple, out bool paste)
    {
        var chord = apple ? KeyModifiers.Meta : KeyModifiers.Control | KeyModifiers.Shift;
        paste = key.CodePoint is 'v' or 'V';
        return (modifiers & Active) == chord && (paste || key.CodePoint is 'c' or 'C');
    }

    private static int ModifierNumber(KeyModifiers m) => 1 + (m.HasFlag(KeyModifiers.Shift) ? 1 : 0) +
        (m.HasFlag(KeyModifiers.Alt) ? 2 : 0) + (m.HasFlag(KeyModifiers.Control) ? 4 : 0) + (m.HasFlag(KeyModifiers.Meta) ? 8 : 0);

    private static (int Base, int Upper) Shifted(int code, bool shift)
    {
        if (!shift || code > 127) return (code, code);
        var ch = (char)code;
        if (char.IsAsciiLetter(ch)) return (char.ToLowerInvariant(ch), char.ToUpperInvariant(ch));
        const string symbols = "`~1!2@3#4$5%6^7&8*9(0)-_=+[{]}\\|;:'\",<.>/?";
        int index = symbols.IndexOf(ch);
        return index < 0 ? (code, code) : (symbols[index & ~1], symbols[index | 1]);
    }

    private static int Special(NamedKey name, bool all) => name switch
    {
        >= NamedKey.F13 and <= NamedKey.F24 => 57376 + (name - NamedKey.F13),
        NamedKey.ScrollLock => 57359, NamedKey.NumLock when all => 57360, NamedKey.PrintScreen => 57361,
        NamedKey.Pause => 57362, NamedKey.ContextMenu => 57363, NamedKey.MediaPlayPause => 57430,
        NamedKey.MediaStop => 57432, NamedKey.MediaTrackNext => 57435, NamedKey.MediaTrackPrevious => 57436,
        NamedKey.AudioVolumeDown => 57438, NamedKey.AudioVolumeUp => 57439, NamedKey.AudioVolumeMute => 57440,
        NamedKey.Meta when all => 57444, _ => 0
    };

    public string? Encode(Key key, KeyModifiers modifiers)
    {
        var mods = modifiers & Active;
        int number = ModifierNumber(mods);
        var name = key.Named;
        char navigation = name switch
        {
            NamedKey.ArrowUp => 'A', NamedKey.ArrowDown => 'B', NamedKey.ArrowRight => 'C', NamedKey.ArrowLeft => 'D',
            NamedKey.Home => 'H', NamedKey.End => 'F', NamedKey.F1 => 'P', NamedKey.F2 => 'Q',
            NamedKey.F3 => 'R', NamedKey.F4 => 'S', _ => '\0'
        };
        int tilde = name switch
        {
            NamedKey.Insert => 2, NamedKey.Delete => 3, NamedKey.PageUp => 5, NamedKey.PageDown => 6,
            >= NamedKey.F5 and <= NamedKey.F20 => Functions[name - NamedKey.F5], _ => 0
        };
        int code = name switch
        {
            NamedKey.Tab => 9, NamedKey.Enter => 13, NamedKey.Escape => 27, NamedKey.Backspace => 127,
            NamedKey.Character when key.CodePoint >= 32 => key.CodePoint, _ => 0
        };
        var (basis, shifted) = Shifted(code, mods.HasFlag(KeyModifiers.Shift));
        if ((Keyboard & (Disambiguate | Events | AllKeys)) != 0)
        {
            int special = Special(name, (Keyboard & AllKeys) != 0);
            bool associate = key.IsCharacter && code > 0 && (Keyboard & AssociatedText) != 0;
            string suffix = number == 1 && !associate ? "" : $";{number}";
            if (associate) suffix += $";{shifted}";
            if (name == NamedKey.F3) return $"{Csi}13{suffix}~";
            if (special != 0) return $"{Csi}{special}{suffix}u";
            if (navigation != 0) return $"{Csi}{(suffix.Length == 0 ? "" : "1")}{suffix}{navigation}";
            if (tilde != 0) return $"{Csi}{tilde}{suffix}~";
            if (basis != 0)
            {
                string alternate = (Keyboard & AlternateKeys) != 0 && basis != shifted ? $":{shifted}" : "";
                return $"{Csi}{basis}{alternate}{suffix}u";
            }
        }
        if (Keyboard == 0 && OtherKeys == 2 && number != 1 && code != 0) return $"{Csi}27;{number};{basis}~";
        if (code is 9 or 13 or 27 or 127 && mods == 0) return ((char)code).ToString();
        if (name == NamedKey.Enter && mods == KeyModifiers.Shift) return "\n";
        if (name == NamedKey.Enter && mods == KeyModifiers.Alt) return Esc + "\r";
        if (name == NamedKey.Tab && mods == KeyModifiers.Shift) return Csi + "Z";
        if (name == NamedKey.Backspace)
            return mods switch
            {
                KeyModifiers.Shift => "\u007f", KeyModifiers.Control => "\b", KeyModifiers.Alt => Esc + "\u007f", _ => null
            };
        int legacy = ModifierNumber(mods & ~KeyModifiers.Meta);
        if (navigation != 0)
        {
            if (mods != 0) return $"{Csi}1;{legacy}{navigation}";
            return ((Modes & ApplicationCursor) != 0 || name is >= NamedKey.F1 and <= NamedKey.F4 ? Esc + "O" : Csi) + navigation;
        }
        if (tilde != 0) return mods == 0 ? $"{Csi}{tilde}~" : $"{Csi}{tilde};{legacy}~";
        if (!key.IsCharacter || code is < 32 or > 126) return null;
        if (mods == KeyModifiers.Control && code is ' ' or '@') return "\0";
        if ((mods & ~KeyModifiers.Shift) == KeyModifiers.Control)
        {
            if (code is >= 'a' and <= 'z' or >= 'A' and <= '_') return ((char)(code & 31)).ToString();
            if (code == '?') return "\u007f";
        }
        if ((mods & ~KeyModifiers.Shift) == KeyModifiers.Alt) return Esc + (char)shifted;
        return null;
    }

    public string Committed(ReadOnlySpan<char> input, KeyModifiers sticky)
    {
        if (input.IsEmpty) return "";
        var output = new StringBuilder();
        foreach (var rune in input.EnumerateRunes())
        {
            var key = rune.Value switch
            {
                '\n' or '\r' => Key.Enter, '\t' => Key.Tab, _ => Key.FromCodePoint(rune.Value)
            };
            output.Append(Encode(key, sticky) ?? rune.ToString());
            sticky = 0;
        }
        return output.ToString();
    }

    public byte[] Mouse(int column, int row, PointerButton button, KeyModifiers modifiers, bool pressed,
        bool motion = false, int wheel = 0)
    {
        if (!ReportsMouse(modifiers) || column < 0 || row < 0) return [];
        if (motion && (Modes & MouseMotion) == 0 && ((Modes & MouseDrag) == 0 || button == PointerButton.None)) return [];
        int kind = button switch
        {
            PointerButton.Primary => 0, PointerButton.Middle => 1, PointerButton.Secondary => 2, _ => 3
        };
        if (motion) kind += 32;
        if (wheel != 0) kind = wheel > 0 ? 64 : 65;
        int flags = (ModifierNumber(modifiers & ~KeyModifiers.Meta) - 1) * 4;
        byte[] report;
        if ((Modes & SgrMouse) != 0)
            report = Encoding.ASCII.GetBytes($"{Csi}<{kind + flags};{column + 1};{row + 1}{(pressed ? 'M' : 'm')}");
        else
        {
            bool utf8 = (Modes & Utf8Mouse) != 0;
            if (Math.Max(column, row) >= (utf8 ? 2015 : 223)) return [];
            var position = new string([(char)(33 + column), (char)(33 + row)]);
            report = [27, 91, 77, (byte)(32 + flags + (pressed ? kind : 3)),
                .. (utf8 ? Encoding.UTF8 : Encoding.Latin1).GetBytes(position)];
        }
        if (wheel is >= -1 and <= 1) return report;
        int repeats = Math.Abs(Math.Clamp(wheel, -200, 200));
        var batch = new byte[report.Length * repeats];
        for (int offset = 0; offset < batch.Length; offset += report.Length) report.CopyTo(batch, offset);
        return batch;
    }
}
