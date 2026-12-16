using Fuju;
using Fuju.Input;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed partial class TerminalViewport
    {
        private Node KeyBar()
        {
            var bar = Row().Gap(3).AlignItems(Align.Center).AccessibleName(owner.L("terminal.key_bar"));
            void Add(string text, string name, string test, Action action, KeyModifiers latch = 0)
            {
                var button = Row(Text(text).FontSize(15).Font(Design.TerminalFont)).Justify(Justify.Center).AlignItems(Align.Center)
                    .Height(42).MinWidth(40).Padding(8, 0).CornerRadius(6).AccessibleName(name).Clickable(action)
                    .Focusable(false).TestId("terminal-key-" + test);
                if (latch != 0)
                    button.Background(() => (sticky.Value & (int)latch) != 0 ? Design.Active : Design.Secondary);
                else button.Background(Design.Secondary);
                bar.Add(button);
            }

            void Send(Key key, KeyModifiers locked)
            {
                var modifiers = (KeyModifiers)sticky.Value | locked;
                sticky.Value = 0;
                if (screen.Input.Encode(key, modifiers) is { } text) Write(text);
                else if (key.IsCharacter) Write(char.ConvertFromUtf32(key.CodePoint));
            }

            void Special(string label, string name, Key key, KeyModifiers modifiers = 0)
                => Add(label, owner.L("terminal.key_" + name), name, () => Send(key, modifiers));

            Special("Esc", "escape", Key.Escape);
            Special("Tab", "tab", Key.Tab);
            Add("Ctrl", owner.L("terminal.key_control"), "control", () => sticky.Value ^= (int)KeyModifiers.Control, KeyModifiers.Control);
            Add("Alt", owner.L("terminal.key_alt"), "alt", () => sticky.Value ^= (int)KeyModifiers.Alt, KeyModifiers.Alt);
            Special("←", "left", Key.ArrowLeft);
            Special("↑", "up", Key.ArrowUp);
            Special("↓", "down", Key.ArrowDown);
            Special("→", "right", Key.ArrowRight);
            Special("^C", "ctrl_c", Key.FromCodePoint('c'), KeyModifiers.Control);
            Special("^D", "ctrl_d", Key.FromCodePoint('d'), KeyModifiers.Control);
            foreach (var (name, ch) in new[]
            {
                ("dash", '-'), ("slash", '/'), ("pipe", '|'), ("tilde", '~'), ("colon", ':'), ("period", '.'), ("underscore", '_')
            })
                Add(ch.ToString(), owner.L("terminal.key_symbol").Replace("%{symbol}", ch.ToString()), name,
                    () => Send(Key.FromCodePoint(ch), 0));
            return ScrollView(bar, ScrollAxes.Horizontal).Focusable(false).Height(46).TestId("terminal-special-keys");
        }
    }
}
