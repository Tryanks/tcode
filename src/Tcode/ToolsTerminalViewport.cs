using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Graphics;
using Fuju.Input;
using Fuju.Platform;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed partial class TerminalViewport(Workspace owner, ulong id, TerminalScreen screen) : Component, ITextInputTarget
    {
        private readonly Signal<bool> focused = new(false);
        private readonly Signal<int> sticky = new(0);
        private CanvasNode canvas = null!;
        private Fuju.Scope? viewport;
        private Size cell = new(8, 16);
        private (int Cols, int Rows, int Width, int Height, long Generation) sent;
        private string composition = "";
        private int insertion;
        private bool blink = true;
        private bool blinking;
        private static bool Apple => OperatingSystem.IsMacOS() || OperatingSystem.IsIOS();
        private bool Current => owner.terminalFrames.GetValueOrDefault(id) == screen && owner.SessionId == owner.subscribedThread;
        private bool Editable => Current && owner.TerminalWritable && !screen.Exited;
        private bool CanSend => IsMounted && Editable;

        protected override Node Build()
        {
            viewport = Fuju.Scope.CurrentScope;
            blink = true;
            blinking = following = false;
            dragSpeed = 0;
            screen.View = this;
            this.OnFocusChanged(FocusChanged).OnKeyDown(PressedKey).Focusable(!owner.ViewOnly)
                .AccessibleName(owner.L("terminal.title")).ContextMenu(Menu());
            canvas = Canvas(Paint).Font(Design.TerminalFont).AccessibleName(owner.L("terminal.content"))
                .OnPointerPressed(Pressed).OnPointerMoved(Moved).OnPointerReleased(Released).OnScroll(Scrolled, first: true)
                .OnContextRequested(Context).Draggable(Drag, threshold: 2).Grow().TestId($"terminal-grid-{id}");
            if (owner.IsLocalHost && !owner.ViewOnly)
                canvas.DropTarget(DragEffects.Copy, DataFormat.Files).DragOver(style => style.Background(Design.Hover)).OnDrop(Drop);
            if (owner.ActiveTerminal == id && !owner.ViewOnly)
                owner.window.Post(() => { if (IsMounted && Current && owner.KeyboardPane && owner.ActiveTerminal == id) Focus(); });
            return Column(canvas, Show(() => focused.Value && (Design.Compact || owner.window.KeyboardInsets.Bottom > 0), KeyBar))
                .Padding(7).AlignItems(Align.Stretch).Background(Design.Popover).Grow();
        }

        private void RunInViewport(Func<Task> callback)
        {
            if (viewport is { IsDisposed: false }) _ = viewport.Run(callback);
        }

        private void Paint(CanvasContext context)
        {
            _ = owner.ToolRevision;
            const string sample = "MMMMMMMMMM";
            Size text = context.MeasureText(sample, 13, 400);
            cell = new(Math.Max(1, text.Width / sample.Length), Math.Max(15, MathF.Ceiling(text.Height)));
            screen.Paint(context, cell, IsFocused, blink, composition, insertion);
            if (IsFocused && screen.Blinks && !screen.Exited && !blinking) RunInViewport(Blink);
            Size size = context.Size;
            if (size.Width < cell.Width || size.Height < cell.Height || WindowHost is not { } host || !CanSend) return;
            var dims = (Cols: Math.Clamp((int)(size.Width / cell.Width), 1, 1000),
                Rows: Math.Clamp((int)(size.Height / cell.Height), 1, 1000),
                Width: Math.Max(1, (int)MathF.Round(cell.Width * host.Scale)),
                Height: Math.Max(1, (int)MathF.Round(cell.Height * host.Scale)), screen.Generation);
            if (sent == dims) return;
            sent = dims;
            host.AppWindow.Post(() =>
            {
                if (CanSend && sent == dims)
                    owner.Command("resize_terminal", new()
                    {
                        ["terminal_id"] = id, ["cols"] = dims.Cols, ["rows"] = dims.Rows,
                        ["cell_width"] = dims.Width, ["cell_height"] = dims.Height
                    });
            });
        }

        private async Task Blink()
        {
            blinking = true;
            try
            {
                while (IsMounted && IsFocused && screen.Blinks && !screen.Exited)
                {
                    await Task.Delay(550, Unmounted);
                    if (!IsMounted) break;
                    blink = !blink;
                    canvas.InvalidatePaint();
                }
            }
            catch (OperationCanceledException) { }
            blink = true;
            blinking = false;
        }

        protected override void OnUnmount()
        {
            if (screen.View == this) screen.View = null;
            base.OnUnmount();
        }

        private void FocusChanged(bool value)
        {
            focused.Value = value;
            if (value) owner.ActivateTerminal(id);
            else
            {
                sticky.Value = 0;
                insertion = 0;
                composition = "";
            }
            if (screen.Input.ReportsFocus) Write(value ? "\u001b[I" : "\u001b[O", reset: false);
            blink = true;
            canvas.InvalidatePaint();
        }

        private void Write(string value, bool reset = true) => Write(Encoding.UTF8.GetBytes(value), reset);

        private void Write(byte[] bytes, bool reset)
        {
            if (!CanSend || bytes.Length == 0) return;
            if (reset) screen.ResetView();
            blink = true;
            owner.Command("terminal_input", new() { ["terminal_id"] = id, ["bytes"] = Convert.ToBase64String(bytes) });
            canvas.InvalidatePaint();
        }

        private void PressedKey(KeyEventArgs e)
        {
            if (TerminalInput.CopyOrPaste(e.Key, e.Modifiers, Apple, out var paste))
            {
                if (paste) RunInViewport(Paste);
                else Copy();
                e.Handled = true;
                return;
            }
            if (!CanSend || composition.Length > 0) return;
            var result = screen.Input.Encode(e.Key, e.Modifiers | (KeyModifiers)sticky.Value);
            if (result == null) return;
            sticky.Value = 0;
            Write(result);
            e.Handled = true;
        }

        TextInputPurpose ITextInputTarget.Purpose => TextInputPurpose.MultilineText;

        Rect ITextInputTarget.CaretBounds
        {
            get
            {
                var cursor = screen.Caret(cell);
                return new(canvas.Bounds.X + cursor.X + insertion * cell.Width, canvas.Bounds.Y + cursor.Y, cell.Width, cell.Height);
            }
        }

        void ITextInputTarget.OnTextInput(ReadOnlySpan<char> text)
        {
            if (text.IsEmpty || !CanSend) return;
            composition = "";
            insertion = 0;
            var mods = (KeyModifiers)sticky.Value;
            sticky.Value = 0;
            Write(screen.Input.Committed(text, mods));
        }

        void ITextInputTarget.OnCompositionStart() => screen.ResetView();

        void ITextInputTarget.OnCompositionUpdate(ReadOnlySpan<char> text, int selectionStart, int selectionLength)
        {
            composition = text.ToString();
            insertion = Math.Clamp(selectionStart + selectionLength, 0, text.Length);
            canvas.InvalidatePaint();
        }

        void ITextInputTarget.OnCompositionEnd()
        {
            composition = "";
            insertion = 0;
            canvas.InvalidatePaint();
        }

        bool ITextInputTarget.OnTextCommand(TextCommand command, bool extendSelection)
        {
            switch (command)
            {
                case TextCommand.Copy: Copy(); return true;
                case TextCommand.Paste: RunInViewport(Paste); return true;
                case TextCommand.SelectAll: SelectAll(); return true;
                case TextCommand.ScrollToStart: screen.Scroll(screen.History); canvas.InvalidatePaint(); return true;
                case TextCommand.ScrollToEnd: screen.Scroll(-screen.History); canvas.InvalidatePaint(); return true;
            }
            var key = command switch
            {
                TextCommand.DeleteBackward => Key.Backspace, TextCommand.DeleteForward => Key.Delete,
                TextCommand.InsertLineBreak => Key.Enter, TextCommand.MoveLineStart => Key.Home,
                TextCommand.MoveLineEnd => Key.End, TextCommand.MoveLeft => Key.ArrowLeft,
                TextCommand.MoveRight => Key.ArrowRight, TextCommand.MoveUp => Key.ArrowUp,
                TextCommand.MoveDown => Key.ArrowDown, TextCommand.MovePageDown => Key.PageDown,
                TextCommand.MovePageUp => Key.PageUp, _ => default
            };
            if (key == default || !CanSend || screen.Input.Encode(key, extendSelection ? KeyModifiers.Shift : 0) is not { } bytes)
                return false;
            Write(bytes);
            return true;
        }

        private void SelectAll()
        {
            screen.SelectAll();
            canvas.InvalidatePaint();
        }

        private void Copy()
        {
            if (screen.SelectedText() is { } text) owner.CopyTerminalText(text.Text);
        }

        private async Task Paste()
        {
            if (!CanSend || owner.window.Clipboard is not { } clipboard) return;
            try
            {
                var text = await clipboard.GetTextAsync(Unmounted);
                if (!string.IsNullOrEmpty(text)) Write(screen.Input.Paste(text));
            }
            catch (OperationCanceledException) when (!IsMounted) { }
            catch (Exception error) { if (IsMounted) owner.Error = error.Message; }
        }

        private async Task Drop(DropEventArgs e)
        {
            if (!CanSend || !owner.IsLocalHost) { e.Effect = DragEffects.None; return; }
            try
            {
                var files = await e.Data.GetFilesAsync(Unmounted);
                if (files is not { Length: > 0 } || !CanSend) return;
                var paths = files.Select(file => file.LocalPath).OfType<string>().Where(Path.IsPathFullyQualified);
                Write(TerminalInput.QuotePaths(paths));
                Focus();
            }
            catch (OperationCanceledException) when (!IsMounted) { }
            catch (Exception error) { if (IsMounted) owner.Error = error.Message; }
        }

        private void Capture()
        {
            if (!Current || !owner.TerminalWritable || screen.SelectedText() is not { } selection) return;
            owner.Command("capture_terminal_selection", new()
            {
                ["session_id"] = owner.SessionId, ["terminal_id"] = id,
                ["selection"] = new JsonObject
                {
                    ["line_start"] = selection.Start, ["line_end"] = selection.End, ["text"] = selection.Text
                }
            });
        }

        private MenuEntry[] Menu() =>
        [
            MenuFlyoutItem(owner.L("terminal.copy"), Copy, isEnabled: () => screen.HasSelection),
            MenuFlyoutItem(owner.L("terminal.paste"), () => RunInViewport(Paste), isEnabled: () => Editable),
            MenuFlyoutItem(owner.L("terminal.select_all"), SelectAll),
            MenuFlyoutSeparator(),
            MenuFlyoutItem(owner.L("terminal.clear"), () => owner.Command("clear_terminal", new() { ["terminal_id"] = id }),
                isEnabled: () => Editable),
            MenuFlyoutItem(owner.L("terminal.add_context"), Capture,
                isEnabled: () => owner.TerminalWritable && screen.HasSelection)
        ];
    }
}
