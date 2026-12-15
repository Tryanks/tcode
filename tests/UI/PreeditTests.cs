using Fuju;
using Fuju.Input;
using Fuju.Platform;

namespace Tcode.Tests;

[TestClass]
public sealed class PreeditTests
{
    [TestMethod]
    public void TapsMoveTheComposerCaretInsideMarkedTextAndCommitAsOneEdit()
    {
        using var fixture = new TimelineFixture(("thread", [
            """{"type":"turn_started","turn_id":"one"}""",
            """{"type":"turn_completed","turn_id":"one","status":"completed"}"""
        ]));
        var app = fixture.App;
        app.Click("message-input");
        var editor = (TextEditorNode)app.FindByTestId("message-input");
        ITextInputTarget target = editor;
        const string prefix = "Draft ";
        app.Type(prefix);
        app.Window.CompositionStart();
        app.Window.CompositionUpdate("nihao", 5, 0);
        app.RunUntilIdle();

        void Tap(int offset, int expected, string marked = "nihao")
        {
            var origin = editor.BoundsInWindow;
            var rect = target.TextBounds(offset, 0);
            app.Window.Click(new Point(origin.X + rect.X + 0.5f, origin.Y + rect.Y + rect.Height / 2));
            app.RunUntilIdle();
            Assert.IsTrue(editor.IsComposing);
            Assert.AreEqual(prefix + marked, editor.Text);
            Assert.AreEqual((expected, expected), editor.Selection);
            Assert.AreEqual(target.TextBounds(expected, 0).X, target.CaretBounds.X, 1f);
        }
        Tap(prefix.Length + 2, prefix.Length + 2);
        Tap(1, prefix.Length + 2);
        Tap(prefix.Length + 5, prefix.Length + 5);
        Tap(prefix.Length + 3, prefix.Length + 3);
        app.Window.Type("你好");
        app.Window.CompositionEnd();
        app.RunUntilIdle();
        Assert.IsFalse(editor.IsComposing);
        Assert.AreEqual(prefix + "你好", editor.Text);
        Assert.IsTrue(target.OnTextCommand(TextCommand.Undo, false));
        Assert.AreEqual(prefix, editor.Text);

        const string kana = "かなう";
        app.Window.CompositionStart();
        app.Window.CompositionUpdate(kana, 3, 0);
        app.RunUntilIdle();
        Tap(prefix.Length + 1, prefix.Length + 1, kana);
        app.Window.CompositionUpdate("叶う", 2, 0);
        app.RunUntilIdle();
        Tap(prefix.Length, prefix.Length, "叶う");
        app.Window.CompositionEnd();
        app.RunUntilIdle();
        Assert.AreEqual(prefix, editor.Text);
    }
}
