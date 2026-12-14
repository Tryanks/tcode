using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Platform;

namespace Tcode.Tests;

[TestClass]
public sealed class TerminalInputTests
{
    [TestMethod]
    public void ModifierEncodingRespectsApplicationCursorKittyAndModifyOtherKeys()
    {
        var input = new TerminalInput(0);
        var app = new TerminalInput(2);
        var kitty = new TerminalInput(0, 1, 2);
        var extended = new TerminalInput(0, 1 | 4 | 16);
        var modify = new TerminalInput(0, 0, 2);
        const KeyModifiers shift = KeyModifiers.Shift, control = KeyModifiers.Control, alt = KeyModifiers.Alt;
        Assert.IsNull(input.Encode(Key.FromCodePoint('a'), 0));
        Assert.AreEqual("\u0003", input.Encode(Key.FromCodePoint('c'), control));
        Assert.AreEqual("\u007f", input.Encode(Key.FromCodePoint('?'), control));
        Assert.AreEqual("\u001b[A", input.Encode(Key.ArrowUp, 0));
        Assert.AreEqual("\u001bOA", app.Encode(Key.ArrowUp, 0));
        Assert.AreEqual("\u001b[1;6A", app.Encode(Key.ArrowUp, shift | control));
        Assert.AreEqual("\u001bOP", input.Encode(Key.FromNamed(NamedKey.F1), 0));
        Assert.AreEqual("\u001b[34~", input.Encode(Key.FromNamed(NamedKey.F20), 0));
        Assert.AreEqual("\u001b[15;3~", input.Encode(Key.FromNamed(NamedKey.F5), alt));
        Assert.AreEqual("\n", input.Encode(Key.Enter, shift));
        Assert.AreEqual("\u001b[Z", input.Encode(Key.Tab, shift));
        Assert.AreEqual("\u001b[27u", kitty.Encode(Key.Escape, 0));
        Assert.AreEqual("\u001b[97;6u", kitty.Encode(Key.FromCodePoint('a'), shift | control));
        Assert.AreEqual("\u001b[97:65;2;65u", extended.Encode(Key.FromCodePoint('a'), shift));
        Assert.AreEqual("\u001b[49:33;2;33u", extended.Encode(Key.FromCodePoint('!'), shift));
        Assert.AreEqual("\u001b[20013;1;20013u", extended.Committed("中", 0));
        Assert.AreEqual("\u001b[57376u", kitty.Encode(Key.FromNamed(NamedKey.F13), 0));
        Assert.AreEqual("\u001b[13~", kitty.Encode(Key.FromNamed(NamedKey.F3), 0));
        Assert.AreEqual("\u001b[27;5;97~", modify.Encode(Key.FromCodePoint('a'), control));
        Assert.AreEqual("\u001b[97;5u", kitty.Encode(Key.FromCodePoint('a'), control));
        Assert.AreEqual("\u0003c中\r", input.Committed("cc中\n", control));
        Assert.AreEqual("\u001ba2", input.Committed("a2", alt));
    }

    [TestMethod]
    public void PasteAndMouseReportsPreserveBytesAndAllowLocalSelection()
    {
        var input = new TerminalInput(8);
        var sgr = new TerminalInput(16 | 32 | 8192);
        Assert.AreEqual("a\rb\rc", input.Paste("a\r\nb\nc"));
        Assert.AreEqual("\u001b[200~a\n[201~b\u001b[201~", sgr.Paste("a\n\u001b[201~b"));
        Assert.AreEqual("'a b' 'c'\\''d'", TerminalInput.QuotePaths(["a b", "c'd"]));
        Assert.IsFalse(TerminalInput.CopyOrPaste(Key.FromCodePoint('c'), KeyModifiers.Control, false, out _));
        Assert.IsTrue(TerminalInput.CopyOrPaste(Key.FromCodePoint('V'), KeyModifiers.Shift | KeyModifiers.Control, false, out var paste));
        Assert.IsTrue(paste);
        Assert.IsTrue(TerminalInput.CopyOrPaste(Key.FromCodePoint('c'), KeyModifiers.Meta, true, out paste));
        Assert.IsFalse(paste);
        CollectionAssert.AreEqual(new byte[] { 27, 91, 77, 32, 161, 35 }, input.Mouse(128, 2, PointerButton.Primary, 0, true));
        Assert.AreEqual("\u001b[<16;6;3m", Encoding.ASCII.GetString(sgr.Mouse(5, 2, PointerButton.Primary, KeyModifiers.Control, false)));
        Assert.AreEqual("\u001b[<32;6;3M", Encoding.ASCII.GetString(sgr.Mouse(5, 2, PointerButton.Primary, 0, true, true)));
        Assert.IsEmpty(sgr.Mouse(5, 2, PointerButton.None, 0, true, true));
        Assert.IsEmpty(input.Mouse(5, 2, PointerButton.Primary, KeyModifiers.Shift, true));
        Assert.IsEmpty(input.Mouse(223, 0, PointerButton.Primary, 0, true));
        Assert.AreEqual("\u001b[<65;1;2M\u001b[<65;1;2M",
            Encoding.ASCII.GetString(sgr.Mouse(0, 1, PointerButton.None, 0, true, wheel: -2)));
    }

    [TestMethod]
    public void WrappedGridSelectionLinksAndScrollbackFollowTheRetainedRows()
    {
        static JsonObject Line(string value, bool wrapped = false)
        {
            var cells = new JsonArray();
            foreach (var item in value) cells.Add(new JsonObject { ["text"] = item.ToString() });
            return new() { ["cells"] = cells, ["wrapped"] = wrapped };
        }
        var first = Line("https://exam", true);
        var second = Line("ple.org end");
        var third = Line("c");
        third["cells"]!.AsArray().Add(new JsonObject { ["text"] = "中", ["width"] = "wide" });
        third["cells"]!.AsArray().Add(new JsonObject { ["width"] = "spacer" });
        third["cells"]!.AsArray().Add(new JsonObject { ["text"] = "é" });
        var screen = new Workspace.TerminalScreen();
        screen.Set(new JsonObject
        {
            ["cols"] = 12, ["rows"] = 3, ["history"] = new JsonArray(Line("history")),
            ["visible"] = new JsonArray(first, second, third), ["lines_evicted"] = 4L
        });
        Assert.AreEqual("https://example.org/", screen.LinkAt(screen.Point(1, 1, false))?.AbsoluteUri);
        screen.Start(screen.Point(1, 9, false), 2, false);
        Assert.AreEqual("end", screen.SelectedText()?.Text);
        screen.Start(screen.Point(2, 2, false), 3, false);
        Assert.AreEqual("c中é", screen.SelectedText()?.Text);
        screen.Start(screen.Point(0, 0, false), 1, false);
        screen.Update(screen.Point(1, 6, true));
        Assert.AreEqual((2, 3, "https://example.org"), screen.SelectedText());
        screen.Scroll(1);
        screen.Apply(new JsonObject
        {
            ["cols"] = 12, ["rows"] = 3, ["lines_evicted"] = 4L, ["scrolled"] = 1,
            ["history"] = new JsonObject { ["type"] = "appended", ["content"] = new JsonArray(first.DeepClone()) },
            ["rows_replaced"] = new JsonArray(new JsonObject { ["index"] = 2, ["row"] = Line("last") })
        });
        Assert.AreEqual(2, screen.Offset);
        Assert.AreEqual("https://example.org", screen.SelectedText()?.Text);
        screen.SelectAll();
        Assert.AreEqual("history\nhttps://example.org end\nc中é\nlast", screen.SelectedText()?.Text);
        screen.Apply(new JsonObject { ["cols"] = 16, ["rows"] = 3, ["lines_evicted"] = 4L });
        Assert.AreEqual(0, screen.Offset);
        Assert.IsFalse(screen.HasSelection);
    }
}
