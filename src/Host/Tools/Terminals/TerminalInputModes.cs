using System.Buffers;
using System.Buffers.Text;
using System.Globalization;
using System.Text.Unicode;
using System.Text;

namespace Tcode.Host;

internal sealed record TerminalClipboard(string Text, bool Selection);

internal sealed class TerminalInputModes
{
    private enum State { Text, Escape, Control, String, StringEnd }

    private const int OscLimit = 64 * 1024 * 1024;
    private MemoryStream osc = new();
    private bool collecting;
    private TerminalClipboard? clipboard;
    private (int Columns, int Rows, int Width, int Height) size = (80, 24, 0, 0);
    private readonly StringBuilder sequence = new(32);
    private readonly Stack<int> keyboardStack = [];
    private State state;
    public int Keyboard { get; private set; }
    public int? OtherKeys { get; private set; }
    public int Flags { get; private set; }
    public string? WorkingDirectory { get; private set; }

    public void Resize(int columns, int rows, int width, int height) => size = (columns, rows, width, height);

    public TerminalClipboard? TakeClipboard()
    {
        var value = clipboard;
        clipboard = null;
        return value;
    }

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
                    collecting = c == ']';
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
                        if (sequence.Length > 0 && c is 'h' or 'l' or 'm' or 'n' or 'u' or 't')
                            Apply(sequence.ToString(), c, respond);
                        state = State.Text;
                    }
                    else if (c == '\x1b') state = State.Escape;
                    else if (sequence.Length < 64) sequence.Append(c);
                    else state = State.Text;
                    break;
                case State.String:
                    if (c == '\x1b') state = State.StringEnd;
                    else if (c == '\a') FinishString("\a", respond);
                    else if (c is '\x18' or '\x1a') ClearString();
                    else if (collecting)
                    {
                        if (osc.Length >= OscLimit || osc.Length == 0 && c is not ('5' or '7')) collecting = false;
                        else osc.WriteByte(b);
                    }
                    break;
                case State.StringEnd:
                    if (c != '\\')
                    {
                        ClearString();
                        goto case State.Escape;
                    }
                    FinishString("\x1b\\", respond);
                    break;
            }
        }
    }

    private void ClearString()
    {
        state = State.Text;
        collecting = false;
        if (osc.Capacity > 8192) osc = new();
        else osc.SetLength(0);
    }

    private void FinishString(string terminator, Action<byte[]> respond)
    {
        if (!collecting) { ClearString(); return; }
        var bytes = osc.GetBuffer().AsSpan(0, (int)osc.Length);
        ClearString();
        if (bytes.StartsWith("7;"u8))
        {
            if (bytes.Length <= 4096 && Uri.TryCreate(Encoding.UTF8.GetString(bytes[2..]), UriKind.Absolute, out var uri)
                && uri.IsFile && !uri.IsUnc) WorkingDirectory = uri.LocalPath;
            return;
        }
        if (!bytes.StartsWith("52;"u8)) return;
        bytes = bytes[3..];
        int split = bytes.IndexOf((byte)';');
        if (split < 0) return;
        char kind = split > 0 ? (char)bytes[0] : 'c';
        if (kind is not ('c' or 'p' or 's')) return;
        var payload = bytes[(split + 1)..];
        if (payload.SequenceEqual("?"u8))
        {
            respond(Encoding.ASCII.GetBytes($"\x1b]52;{kind};{terminator}"));
            return;
        }
        if (Base64.DecodeFromUtf8InPlace(payload, out int length) == OperationStatus.Done && Utf8.IsValid(payload[..length]))
            clipboard = new(Encoding.UTF8.GetString(payload[..length]), kind != 'c');
    }

    private void Apply(string text, char command, Action<byte[]> respond)
    {
        if (command == 't')
        {
            if (text == "14") respond(Encoding.ASCII.GetBytes($"\x1b[4;{size.Height * size.Rows};{size.Width * size.Columns}t"));
            if (text == "16") respond(Encoding.ASCII.GetBytes($"\x1b[6;{size.Height};{size.Width}t"));
            return;
        }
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
