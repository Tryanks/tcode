using System.Text.Json.Nodes;
using Fuju;
using Fuju.Graphics;
using Fuju.Input;
using Fuju.Platform;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private readonly record struct CommandFeed(string Session, string Item, int Columns)
    {
        internal JsonObject Topic() => new() { ["session_id"] = Session, ["item_id"] = Item, ["cols"] = Columns };
    }

    private readonly Dictionary<CommandFeed, CommandScreen> commandScreens = [];

    private void ReadCommandFrame(JsonNode envelope, JsonNode frame, bool full)
    {
        var topic = envelope["topic"]?["content"];
        if (topic?["cols"] is not JsonValue value || !value.TryGetValue<int>(out var columns)) return;
        var feed = new CommandFeed(Field(topic, "session_id"), Field(topic, "item_id"), columns);
        if (commandScreens.TryGetValue(feed, out var screen)) screen.Receive(frame, full);
    }

    internal sealed class CommandScreen(Workspace owner, string session, string item, string key,
        Signal<int> columns, Signal<bool> ready, Signal<bool> clipped) : Component
    {
        internal TerminalScreen Grid { get; } = new();
        private readonly Signal<float> height = new(16);
        private CanvasNode canvas = null!;
        private CommandFeed? watching;
        private Size cell = new(8, 16);
        private int requested, first, offset;
        private float wheel;
        private bool held, touch;
        private int Count => Math.Clamp(Grid.Rows, 1, Design.CompactFor(owner.window) ? 7 : 12);
        private int Maximum => Math.Max(0, Grid.Rows + Grid.History - Count);

        protected override Node Build()
        {
            canvas = Canvas(Paint).Font(Design.TerminalFont).Height(() => height.Value).Focusable()
                .AccessibleName(owner.L("tools.output")).TestId("command-grid-" + item)
                .OnPointerPressed(Press).OnPointerReleased(Release).Draggable(Drag, threshold: 2)
                .OnScroll(Scroll, first: true).OnKeyDown(Shortcut)
                .ContextMenu(MenuFlyoutItem(owner.L("chat.copy_text"), Copy, isEnabled: () => Grid.HasSelection),
                    MenuFlyoutItem(owner.L("terminal.select_all"), SelectAll));
            return canvas;
        }

        protected override void OnUnmount()
        {
            Stop();
            base.OnUnmount();
        }

        private void Stop()
        {
            if (watching is { } feed && owner.commandScreens.GetValueOrDefault(feed) == this)
            {
                owner.commandScreens.Remove(feed);
                owner.Unsubscribe("command_output", feed.Topic());
            }
            watching = null;
        }

        private void Start(int width)
        {
            if (!IsMounted || owner.SessionId != session || width != requested || owner.conversationLog.ItemKey(item) != key) return;
            var feed = new CommandFeed(session, item, width);
            if (watching == feed) return;
            Stop();
            columns.Value = width;
            owner.commandScreens[feed] = this;
            watching = feed;
            owner.Subscribe("command_output", feed.Topic());
        }

        internal void Receive(JsonNode frame, bool full)
        {
            if (!IsMounted || (!full && !ready.Value)) return;
            long end = Grid.Evicted + Grid.History + Grid.Rows;
            if (full) Grid.Set(frame);
            else Grid.Apply(frame);
            int keep = offset == 0 ? 0 : (int)Math.Clamp(offset + Grid.Evicted + Grid.History + Grid.Rows - end, 0, Maximum);
            Move(keep);
            height.Value = Count * cell.Height;
            ready.Value = true;
            clipped.Value = Grid.Evicted > 0;
        }

        private void Paint(CanvasContext context)
        {
            const string sample = "MMMMMMMMMM";
            Size text = context.MeasureText(sample, 13, 400);
            cell = new(Math.Max(1, text.Width / sample.Length), Math.Max(15, MathF.Ceiling(text.Height)));
            if (context.Size.Width >= cell.Width)
            {
                int width = Math.Clamp((int)(context.Size.Width / cell.Width), 1, 400);
                if (requested != width)
                {
                    requested = width;
                    owner.window.Post(() => Start(width));
                }
            }
            Grid.Paint(context, cell, canvas.IsFocused, false, "", 0, first);
            if (Maximum == 0) return;
            float h = context.Size.Height;
            float thumb = Math.Max(10, h * Count / (Maximum + Count));
            float y = (h - thumb) * (Maximum - offset) / Maximum;
            context.FillRect(new(context.Size.Width - 4, y, 3, thumb), context.Foreground.WithAlpha(.4f));
        }

        private void Move(int fromBottom)
        {
            offset = Math.Clamp(fromBottom, 0, Maximum);
            int start = Grid.Rows - Count - offset;
            first = Math.Max(0, start);
            Grid.Scroll(Math.Max(0, -start) - Grid.Offset);
            canvas.InvalidatePaint();
        }

        private void Scroll(ScrollEventArgs e)
        {
            if (e.DeltaY == 0 || (e.DeltaY < 0 ? offset == Maximum : offset == 0)) return;
            Accumulate(-e.DeltaY);
            e.Handled = true;
        }

        private void Accumulate(float delta)
        {
            wheel += delta / cell.Height;
            int lines = (int)wheel;
            wheel -= lines;
            if (lines != 0) Move(offset + lines);
        }

        private TerminalScreen.Position Position(Point at)
        {
            int column = (int)(at.X / cell.Width);
            int row = Math.Clamp((int)(at.Y / cell.Height), 0, Count - 1);
            return Grid.Point(first + row, column, at.X > (column + .5f) * cell.Width);
        }

        private void Press(PointerEventArgs e)
        {
            if (e.Button != PointerButton.Primary || Grid.Rows == 0) return;
            canvas.Focus();
            held = true;
            touch = e.PointerType == PointerType.Touch;
            Grid.Start(Position(e.Position), e.ClickCount, e.Modifiers.HasFlag(KeyModifiers.Shift));
            canvas.InvalidatePaint();
            e.Handled = true;
        }

        private void Release(PointerEventArgs e)
        {
            if (!held) return;
            held = false;
            e.Handled = true;
        }

        private void Drag(DragEventArgs e)
        {
            if (!held) return;
            if (e.Phase is DragPhase.Ended or DragPhase.Cancelled) held = false;
            if (e.Phase == DragPhase.Cancelled) return;
            if (touch) Accumulate(e.Delta.Y);
            else
            {
                if (e.Position.Y < 0) Move(offset + 1);
                if (e.Position.Y > height.Value) Move(offset - 1);
                Grid.Update(Position(e.Position));
                canvas.InvalidatePaint();
            }
        }

        private void Shortcut(KeyEventArgs e)
        {
            var modifier = OperatingSystem.IsMacOS() || OperatingSystem.IsIOS() ? KeyModifiers.Meta : KeyModifiers.Control;
            if (e.Modifiers.HasFlag(modifier) && e.Key.CodePoint is 'c' or 'C') Copy();
            else if (e.Modifiers == modifier && e.Key.CodePoint is 'a' or 'A') SelectAll();
            else if (e.Key == Key.PageUp) Move(offset + Count);
            else if (e.Key == Key.PageDown) Move(offset - Count);
            else if (e.Key == Key.Home) Move(Maximum);
            else if (e.Key == Key.End) Move(0);
            else return;
            e.Handled = true;
        }

        private void SelectAll()
        {
            Grid.SelectAll();
            canvas.InvalidatePaint();
        }

        private void Copy()
        {
            if (Grid.SelectedText() is { } selected && owner.window.Clipboard is { } clipboard)
                _ = clipboard.SetTextAsync(selected.Text);
        }
    }
}
