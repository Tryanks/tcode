using System.Globalization;
using System.Text;

namespace Tcode.Host;

internal sealed class TerminalInputModes
{
    private enum State { Text, Escape, Control, String, StringEnd }

    private readonly StringBuilder sequence = new(32);
    private readonly Stack<int> keyboardStack = [];
    private State state;
    public int Keyboard { get; private set; }
    public int? OtherKeys { get; private set; }
    public int Flags { get; private set; }
    public string? WorkingDirectory { get; private set; }

    public void Read(ReadOnlySpan<byte> bytes, Action<byte[]> respond)
    {
        foreach (var b in bytes)
        {
            var c = (char)b;
            switch (state)
            {
                case State.Text:
                    if (c == '\x1b') state = State.Escape;
                    break;
                case State.Escape:
                    sequence.Clear();
                    state = c switch
                    {
                        '[' => State.Control,
                        ']' or 'P' or '_' or '^' => State.String,
                        '\x1b' => State.Escape,
                        _ => State.Text
                    };
                    if (c == 'c')
                    {
                        Flags = Keyboard = 0;
                        OtherKeys = null;
                        keyboardStack.Clear();
                    }
                    break;
                case State.Control:
                    if (c is >= '@' and <= '~')
                    {
                        if (sequence.Length > 0 && c is 'h' or 'l' or 'm' or 'n' or 'u')
                            Apply(sequence.ToString(), c, respond);
                        state = State.Text;
                    }
                    else if (c == '\x1b') state = State.Escape;
                    else if (sequence.Length < 64) sequence.Append(c);
                    else state = State.Text;
                    break;
                case State.String:
                    if (c == '\x1b') state = State.StringEnd;
                    else if (c == '\a') FinishString();
                    else if (sequence.Length < 4096) sequence.Append(c);
                    break;
                case State.StringEnd:
                    FinishString();
                    break;
            }
        }
    }

    private void FinishString()
    {
        state = State.Text;
        if (sequence.Length is < 3 or >= 4096 || sequence[0] != '7' || sequence[1] != ';') return;
        var path = Encoding.UTF8.GetString(Encoding.Latin1.GetBytes(sequence.ToString(2, sequence.Length - 2)));
        if (Uri.TryCreate(path, UriKind.Absolute, out var uri) && uri.IsFile && !uri.IsUnc)
            WorkingDirectory = uri.LocalPath;
    }

    private void Apply(string text, char command, Action<byte[]> respond)
    {
        if (text[0] == '?' && command is 'h' or 'l')
        {
            foreach (var option in text[1..].Split(';'))
            {
                int flag = option switch { "9" => 1 << 23, "1005" => 1 << 14, "2027" => 1 << 24, _ => 0 };
                Flags = command == 'h' ? Flags | flag : Flags & ~flag;
            }
            return;
        }
        if (text[0] is not ('>' or '<' or '=' or '?')) return;
        var parts = text[1..].Split(';');
        int Value(int index, int fallback = 0) => index < parts.Length &&
            int.TryParse(parts[index], NumberStyles.None, CultureInfo.InvariantCulture, out var v) ? v : fallback;
        if (text[0] == '>' && command is 'm' or 'n' && Value(0) == 4)
        {
            OtherKeys = command == 'n' ? null : Math.Clamp(Value(1), 0, 2);
            return;
        }
        if (command != 'u') return;
        switch (text[0])
        {
            case '?':
                respond(Encoding.ASCII.GetBytes($"\x1b[?{Keyboard}u"));
                break;
            case '>':
                if (keyboardStack.Count < 64) keyboardStack.Push(Keyboard);
                Keyboard = Value(0) & 31;
                break;
            case '<':
                for (var i = Math.Max(1, Value(0)); i > 0 && keyboardStack.TryPop(out var mode); i--)
                    Keyboard = mode;
                break;
            case '=':
                var flags = Value(0) & 31;
                Keyboard = Value(1) switch { 2 => Keyboard | flags, 3 => Keyboard & ~flags, _ => flags };
                break;
        }
    }
}
