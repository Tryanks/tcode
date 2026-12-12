using Fuju;
using Fuju.Fluent;
using Fuju.Graphics;
using Fuju.Input;
using Fuju.Platform;
using Fuju.Theming;
using Terminal.Emulation;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

internal sealed class WorkspaceTerminal(AppWindow host, string directory) : IDisposable
{
    readonly AppWindow window = host;
    readonly Signal<int> revision = new(0);
    TerminalSession? session;
    string? failure;
    int pending;
    volatile bool disposed;

    public Node Build()
    {
        if (session == null && failure == null && !disposed) Start();
        var screen = new Surface(this);
        bool Running()
        {
            _ = revision.Value;
            return session?.Running == true;
        }
        return Column(
            Row(Text("Terminal").FontSize(18).FontWeight(600),
                Text(() =>
                {
                    _ = revision.Value;
                    return session?.Status ?? failure ?? "Closed";
                }).Grow().MinWidth(0).MaxLines(1).Color(FluentColors.TextFillColorSecondary))
                .Gap(12).AlignItems(Align.Center),
            Text(directory).MaxLines(1).FontSize(12).Color(FluentColors.TextFillColorSecondary),
            screen.Grow().MinHeight(0).AccessibleName("Interactive terminal"),
            Wrap(
                Button("Ctrl+C", () => screen.Send("\x03")).Enabled(Running),
                Button("Tab", () => screen.Send("\t")).Enabled(Running),
                Button("Esc", () => screen.Send("\x1b")).Enabled(Running),
                SubtleButton("Copy output", screen.Copy),
                SubtleButton("Paste", screen.Paste),
                SubtleButton("Bottom", screen.Bottom),
                SubtleButton("Stop", () => session?.Dispose()).Enabled(Running),
                Button("New shell", () =>
                {
                    Start();
                    screen.Bottom();
                    Refresh();
                }).Enabled(() => !Running())).Gap(4, 4))
            .Gap(10).Padding(16).AlignItems(Align.Stretch).Grow().MinHeight(0).MinWidth(0);
    }

    void Start()
    {
        if (disposed) return;
        session?.Dispose();
        session = null;
        failure = null;
        try { session = new TerminalSession(directory, Refresh); }
        catch (Exception e) { failure = e.Message; }
    }

    void Refresh()
    {
        if (disposed || Interlocked.Exchange(ref pending, 1) != 0) return;
        window.Post(() =>
        {
            Interlocked.Exchange(ref pending, 0);
            if (!disposed) revision.Value++;
        });
    }

    public void Dispose()
    {
        disposed = true;
        session?.Dispose();
        session = null;
    }

    sealed class Surface : Component, ITextInputTarget
    {
        static readonly FontFamily Monospace = new("Cascadia Mono", "Consolas", "Menlo", "DejaVu Sans Mono", "monospace");
        readonly WorkspaceTerminal owner;
        readonly Signal<long?> anchor = new(null);
        float wheel;
        readonly Signal<string> preedit = new("");
        readonly Signal<bool> focused = new(false);
        const float Inset = 10;

        public Command Copy { get; }
        public Command Paste { get; }

        public Surface(WorkspaceTerminal owner)
        {
            this.owner = owner;
            Copy = new Command(async _ =>
            {
                if (owner.session is { } source && owner.window.Clipboard is { } clipboard)
                    await clipboard.SetTextAsync(source.Read(t => string.Join("\n", t.ReadText(t.ScrollbackCount))));
                Focus();
            });
            Paste = new Command(async ct =>
            {
                if (owner.session is { } target && owner.window.Clipboard is { } clipboard &&
                    await clipboard.GetTextAsync(ct) is { } paste && target == owner.session)
                {
                    paste = paste.Replace("\r\n", "\n").Replace('\n', '\r').Replace("\x1b", "");
                    Send(target.Read(t => t.Modes.BracketedPaste) ? $"\x1b[200~{paste}\x1b[201~" : paste);
                }
            }, () =>
            {
                _ = owner.revision.Value;
                return owner.session?.Running == true;
            });
            this.OnKeyDown(KeyDown).OnPointerPressed(_ => Focus()).OnFocusChanged(value => focused.Value = value)
                .OnScroll(e =>
                {
                    if (owner.session is not { } session || e.DeltaY == 0) return;
                    wheel += e.DeltaY;
                    int lines = (int)(wheel / 18f);
                    if (!e.IsPrecise && lines == 0) lines = Math.Sign(e.DeltaY);
                    wheel = e.IsPrecise ? wheel - lines * 18f : 0;
                    if (lines != 0) Scroll(session, lines);
                    e.Handled = true;
                });
        }

        public TextInputPurpose Purpose => TextInputPurpose.Text;
        public Rect CaretBounds { get; private set; }
        public void OnTextInput(ReadOnlySpan<char> text) => Send(text.ToString());
        public void OnCompositionStart() => preedit.Value = "";
        public void OnCompositionUpdate(ReadOnlySpan<char> text, int start, int length) => preedit.Value = text.ToString();
        public void OnCompositionEnd() => preedit.Value = "";

        void Scroll(TerminalSession session, int lines)
        {
            anchor.Value = session.Read<long?>(t =>
            {
                long bottom = t.ScrollbackLinesPushed;
                long first = bottom - t.ScrollbackCount;
                long current = Math.Clamp(anchor.Peek() ?? bottom, first, bottom);
                return current + lines >= bottom ? null : Math.Max(first, current + lines);
            });
        }

        public void Bottom()
        {
            anchor.Value = null;
            Focus();
        }

        public void Send(string text)
        {
            Bottom();
            owner.session?.Send(text);
        }

        public bool OnTextCommand(TextCommand command, bool extendSelection)
        {
            if (command == TextCommand.Copy) Copy.Execute();
            else if (command == TextCommand.Paste) Paste.Execute();
            else return false;
            return true;
        }

        void KeyDown(KeyEventArgs e)
        {
            bool shift = e.Modifiers.HasFlag(KeyModifiers.Shift);
            if ((e.Modifiers.HasFlag(KeyModifiers.Meta) || shift && e.Modifiers.HasFlag(KeyModifiers.Control))
                && e.Key.IsCharacter && e.Key.CodePoint is 'c' or 'C' or 'v' or 'V')
            {
                (e.Key.CodePoint is 'c' or 'C' ? Copy : Paste).Execute();
                e.Handled = true;
                return;
            }
            if (shift && e.Key.Named is NamedKey.PageUp or NamedKey.PageDown && owner.session is { } session)
            {
                Scroll(session, session.Read(t => e.Key.Named == NamedKey.PageUp ? -t.Rows : t.Rows));
                e.Handled = true;
                return;
            }
            string cursor = owner.session?.Read(t => t.Modes.ApplicationCursorKeys) == true ? "\x1bO" : "\x1b[";
            string? text = e.Key.Named switch
            {
                NamedKey.Enter => "\r",
                NamedKey.Tab => shift ? "\x1b[Z" : "\t",
                NamedKey.Backspace => "\x7f",
                NamedKey.Escape => "\x1b",
                NamedKey.ArrowUp => cursor + "A",
                NamedKey.ArrowDown => cursor + "B",
                NamedKey.ArrowRight => cursor + "C",
                NamedKey.ArrowLeft => cursor + "D",
                NamedKey.Home => cursor + "H",
                NamedKey.End => cursor + "F",
                NamedKey.Insert => "\x1b[2~",
                NamedKey.Delete => "\x1b[3~",
                NamedKey.PageUp => "\x1b[5~",
                NamedKey.PageDown => "\x1b[6~",
                NamedKey.F1 => "\x1bOP",
                NamedKey.F2 => "\x1bOQ",
                NamedKey.F3 => "\x1bOR",
                NamedKey.F4 => "\x1bOS",
                NamedKey.F5 => "\x1b[15~",
                NamedKey.F6 => "\x1b[17~",
                NamedKey.F7 => "\x1b[18~",
                NamedKey.F8 => "\x1b[19~",
                NamedKey.F9 => "\x1b[20~",
                NamedKey.F10 => "\x1b[21~",
                NamedKey.F11 => "\x1b[23~",
                NamedKey.F12 => "\x1b[24~",
                NamedKey.Character when e.Modifiers.HasFlag(KeyModifiers.Control) &&
                    !e.Modifiers.HasFlag(KeyModifiers.Alt) && e.Key.CodePoint is >= '@' and <= '_' or >= 'a' and <= 'z' or 32
                    => ((char)(e.Key.CodePoint & 31)).ToString(),
                _ => null
            };
            if (text == null) return;
            Send(text);
            e.Handled = true;
        }

        protected override Node Build()
        {
            owner.window.Post(() => { if (IsMounted) Focus(); });
            return Canvas(Paint).Font(Monospace).Grow().Background(TerminalPalette.Paper).CornerRadius(8);
        }

        void Paint(CanvasContext canvas)
        {
            _ = owner.revision.Value;
            if (owner.session is not { } session) return;
            Size glyph = canvas.MeasureText("M", 13);
            bool monospace = Math.Abs(glyph.Width - canvas.MeasureText("i", 13).Width) < .01f;
            float width = monospace ? Math.Max(glyph.Width, 6) : 9;
            float height = Math.Max(glyph.Height + 2, 17);
            int columns = Math.Clamp((int)((canvas.Size.Width - Inset * 2) / width), 2, 500);
            int rows = Math.Clamp((int)((canvas.Size.Height - Inset * 2) / height), 1, 300);
            canvas.PushClip(new Rect(0, 0, canvas.Size.Width, canvas.Size.Height));
            session.Read(t =>
            {
                if (columns != t.Columns || rows != t.Rows)
                    owner.window.Post(() =>
                    {
                        if (IsMounted && session == owner.session) session.Resize(columns, rows);
                    });
                int back = anchor.Value is { } first
                    ? (int)Math.Clamp(t.ScrollbackLinesPushed - first, 0, t.ScrollbackCount) : 0;
                if (back > 0)
                {
                    float track = Math.Max(0, canvas.Size.Height - Inset * 2);
                    float thumb = Math.Clamp(track * t.Rows / t.TotalRows, Math.Min(20, track), track);
                    float top = Inset + (track - thumb) * (t.ScrollbackCount - back) / t.ScrollbackCount;
                    canvas.FillRect(new Rect(canvas.Size.Width - 6, top, 3, thumb), TerminalPalette.Ink.WithAlpha(.6f));
                }
                for (int row = 0; row < Math.Min(rows, t.Rows); row++)
                {
                    var line = t.GetRow(t.ScrollbackCount - back + row);
                    TerminalPalette.PaintLine(canvas, line, Inset, Inset + row * height, width, height, t.Modes.ReverseVideo, monospace);
                }
                float x = Inset + t.CursorColumn * width, y = Inset + (t.CursorRow + back) * height;
                CaretBounds = new Rect(x, y, width, height);
                if (t.Modes.CursorVisible && focused.Value && session.Running)
                    canvas.FillRect(new Rect(x, y, 2, height), TerminalPalette.Ink);
                if (preedit.Value.Length > 0)
                    canvas.DrawText(preedit.Value, new Point(x, y), TerminalPalette.Ink, 13);
                return 0;
            });
            canvas.PopClip();
        }
    }
}
