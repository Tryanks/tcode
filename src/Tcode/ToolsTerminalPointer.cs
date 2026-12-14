using Fuju;
using Fuju.Input;
using Fuju.Platform;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed partial class TerminalViewport
    {
        private PointerButton held;
        private KeyModifiers modifiers;
        private bool routed, touching;
        private Uri? pressedLink;
        private (int Row, int Column)? lastReported;
        private int dragSpeed;
        private bool following;
        private Point dragPoint;
        private float wheel;

        private (int Row, int Column) Cell(Point p) => (
            Math.Clamp((int)(p.Y / cell.Height), 0, Math.Max(0, screen.Rows - 1)),
            Math.Clamp((int)(p.X / cell.Width), 0, Math.Max(0, screen.Columns - 1)));

        private TerminalScreen.Position Position(Point p)
        {
            var (row, column) = Cell(p);
            return screen.Point(row, column, p.X > (column + .5f) * cell.Width);
        }

        private Point Local(Point p) => new(p.X - canvas.BoundsInWindow.X, p.Y - canvas.BoundsInWindow.Y);

        private void Context(ContextRequestedEventArgs e)
        {
            if (e.Source == ContextRequestSource.Pointer && CanSend && screen.Input.ReportsMouse(modifiers))
            {
                e.Handled = true;
                return;
            }
            if (e.Position is { } point && !screen.HasSelection)
            {
                screen.Start(Position(Local(point)), 2, false);
                canvas.InvalidatePaint();
            }
        }

        private void Pressed(PointerEventArgs e)
        {
            if (!Current) return;
            if (!owner.ViewOnly) Focus();
            owner.ActivateTerminal(id);
            modifiers = e.Modifiers;
            held = e.Button;
            routed = CanSend && screen.Input.ReportsMouse(modifiers);
            touching = e.PointerType == PointerType.Touch;
            lastReported = null;
            pressedLink = null;
            if (routed)
            {
                var (row, column) = Cell(e.Position);
                Write(screen.Input.Mouse(column, row, held, modifiers, true), false);
            }
            else if (held == PointerButton.Middle)
            {
                if (CanSend && TerminalPlatform.Primary() is { Length: > 0 } content) Write(screen.Input.Paste(content));
            }
            else if (held == PointerButton.Primary)
            {
                var point = Position(e.Position);
                if (modifiers.HasFlag(Apple ? KeyModifiers.Meta : KeyModifiers.Control)) pressedLink = screen.LinkAt(point);
                if (pressedLink == null)
                    screen.Start(point, e.ClickCount, modifiers.HasFlag(KeyModifiers.Shift));
                canvas.InvalidatePaint();
            }
            else if (held == PointerButton.Secondary && !screen.HasSelection)
            {
                screen.Start(Position(e.Position), 2, false);
                canvas.InvalidatePaint();
            }
            e.Handled = true;
        }

        private void Moved(PointerEventArgs e)
        {
            modifiers = e.Modifiers;
            if (!CanSend || !screen.Input.ReportsMouse(modifiers) || held != PointerButton.None && !routed) return;
            Motion(e.Position);
        }

        private void Motion(Point point)
        {
            var position = Cell(point);
            if (position == lastReported) return;
            lastReported = position;
            Write(screen.Input.Mouse(position.Column, position.Row, held, modifiers, true, motion: true), false);
        }

        private void Released(PointerEventArgs e)
        {
            if (held != e.Button) return;
            End(e.Position, false);
            e.Handled = true;
        }

        private void End(Point point, bool cancelled)
        {
            dragSpeed = 0;
            if (routed && held != PointerButton.None)
            {
                var (row, column) = Cell(point);
                Write(screen.Input.Mouse(column, row, held, modifiers & ~KeyModifiers.Shift, false), false);
            }
            else if (!cancelled && pressedLink is { } link && screen.LinkAt(Position(point)) == link)
                RunInViewport(() => Follow(link));
            else if (!cancelled && !touching && held == PointerButton.Primary && pressedLink == null &&
                OperatingSystem.IsLinux() && screen.SelectedText() is { } selected)
                TerminalPlatform.SelectPrimary(selected.Text);
            held = PointerButton.None;
            lastReported = null;
            pressedLink = null;
            routed = false;
            touching = false;
        }

        private async Task Follow(Uri uri)
        {
            if (uri.Scheme is "http" or "https") { await owner.OpenExternal(uri.AbsoluteUri); return; }
            if (!owner.IsLocalHost && uri.Scheme != "mailto") return;
            try
            {
                if (!await UriLauncher.Open(uri)) owner.Error = owner.L("preview.unavailable");
            }
            catch (Exception error) { if (IsMounted) owner.Error = error.Message; }
        }

        private void Drag(DragEventArgs e)
        {
            if (held != PointerButton.Primary) return;
            if (e.Phase is DragPhase.Cancelled or DragPhase.Ended)
            {
                if (!routed && !touching && pressedLink == null && e.Phase == DragPhase.Ended)
                    SelectTo(e.Position);
                End(e.Position, e.Phase == DragPhase.Cancelled);
                return;
            }
            if (routed) { Motion(e.Position); return; }
            if (touching)
            {
                AccumulateWheel(e.Delta.Y, e.Position, modifiers);
                return;
            }
            if (pressedLink != null) return;
            SelectTo(e.Position);
            dragPoint = e.Position;
            float distance = e.Position.Y < 0 ? -e.Position.Y : Math.Min(0, canvas.Bounds.Height - e.Position.Y);
            dragSpeed = (int)Math.Clamp(MathF.CopySign(MathF.Ceiling(Math.Abs(distance) / cell.Height), distance), -15, 15);
            if (dragSpeed != 0 && !following) RunInViewport(FollowDrag);
        }

        private void SelectTo(Point point)
        {
            screen.Update(Position(point));
            canvas.InvalidatePaint();
        }

        private async Task FollowDrag()
        {
            following = true;
            try
            {
                while (IsMounted && Current && dragSpeed != 0)
                {
                    screen.Scroll(dragSpeed);
                    SelectTo(dragPoint);
                    await Task.Delay(35, Unmounted);
                }
            }
            catch (OperationCanceledException) { }
            following = false;
        }

        private void Scrolled(ScrollEventArgs e)
        {
            if (e.DeltaY == 0) return;
            AccumulateWheel(-e.DeltaY, Local(e.Position), e.Modifiers);
            e.Handled = true;
        }

        private void AccumulateWheel(float delta, Point point, KeyModifiers mods)
        {
            wheel += delta / cell.Height;
            int lines = Math.Clamp((int)wheel, -200, 200);
            wheel -= lines;
            if (lines == 0) return;
            if (CanSend && screen.Input.ReportsMouse(mods))
            {
                var (row, column) = Cell(point);
                Write(screen.Input.Mouse(column, row, PointerButton.None, mods, true, wheel: lines), false);
            }
            else if (CanSend && screen.Input.ScrollSendsArrows && !mods.HasFlag(KeyModifiers.Shift))
                Write(string.Concat(Enumerable.Repeat(lines > 0 ? "\u001bOA" : "\u001bOB", Math.Abs(lines))), false);
            else
            {
                screen.Scroll(lines);
                canvas.InvalidatePaint();
            }
        }
    }
}
