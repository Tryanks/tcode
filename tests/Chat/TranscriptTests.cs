using Fuju;
using Fuju.Markdown;
using Fuju.Imaging;
using Fuju.Testing;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Tests;

[TestClass]
public sealed class TranscriptTests
{
    [TestMethod]
    public void StreamingKeepsTheDocumentAndCopiesTheLatestMarkdown()
    {
        Transcript transcript = null!;
        using var ui = UITest.Mount(() => (transcript = new Transcript(AppWindow.Current)).Build(), new Size(360, 500));
        using (transcript)
        {
            var question = new Message(Guid.NewGuid(), "user", "What changed?");
            var answer = new Message(Guid.NewGuid(), "assistant", "A **new");
            transcript.Update([question, answer], true);
            ui.RunUntilIdle();
            var document = ui.Find<MarkdownView>();
            answer = answer with { Text = "A **new feature**.\n\n- [x] Done" };
            transcript.Update([question, answer], false);
            ui.RunUntilIdle();
            Assert.AreSame(document, ui.Find<MarkdownView>());
            ui.Click($"copy-{answer.Id}");
            Assert.AreEqual(answer.Text, ui.Platform.TestClipboard.Text);
            transcript.Update([new Message(Guid.NewGuid(), "user", "Another thread")], false);
            ui.RunUntilIdle();
            Assert.IsEmpty(ui.FindAll<MarkdownView>());
            Assert.IsEmpty(ui.FindAllContainingText("What changed?"));
        }
    }

    [TestMethod]
    public void ImageOnlyPromptOpensTheChosenAttachmentAlongsideADamagedOne()
    {
        Transcript transcript = null!;
        using var ui = UITest.Mount(() => (transcript = new Transcript(AppWindow.Current)).Build(),
            new Size(360, 540), new TestOptions { ImageDecoder = new PngDecoder() });
        using (transcript)
        {
            byte[] pixel = Convert.FromBase64String(
                "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=");
            var prompt = new Message(Guid.NewGuid(), "user", "",
                [new("broken.png", "image/png", [1, 2]), new("pixel.png", "image/png", pixel)]);
            transcript.Update([prompt], false);
            ui.RunUntil(() => ui.FindAll<ImageNode>().Count(n =>
                n.LoadState is ImageLoadState.Loaded or ImageLoadState.Failed) == 2);
            ui.Click(ui.Find<ImageNode>(n => n.LoadState == ImageLoadState.Loaded));
            ui.RunAnimations();
            Assert.IsNotNull(ui.FindByText("pixel.png"));
            ui.Click(ui.FindByText("+"));
            var view = ui.Find<ScrollViewNode>(s => s.ZoomMode == ScrollZoomMode.Enabled);
            Assert.IsGreaterThan(view.MinZoomFactor, view.ZoomFactor);
            ui.Click(ui.FindByText("Fit"));
            Assert.AreEqual(view.MinZoomFactor, view.ZoomFactor);
        }
    }

    [TestMethod]
    public void AnIncomingAnswerFollowsTheBottomUnlessTheReaderScrolledUp()
    {
        Transcript transcript = null!;
        using var ui = UITest.Mount(() => (transcript = new Transcript(AppWindow.Current)).Build(), new Size(430, 300));
        using (transcript)
        {
            var messages = Enumerable.Range(0, 30)
                .Select(i => new Message(Guid.NewGuid(), "user", $"Question {i}")).ToList();
            transcript.Update(messages, true);
            ui.RunUntilIdle();
            var list = ui.Find<ListNode>();
            Assert.IsGreaterThan(0f, list.MaxScrollOffset.Y);
            Assert.AreEqual(list.MaxScrollOffset.Y, list.ScrollOffset.Y, 1f);

            messages.Add(new Message(Guid.NewGuid(), "assistant", "A detailed answer"));
            transcript.Update(messages, true);
            ui.RunUntilIdle();
            Assert.AreEqual(list.MaxScrollOffset.Y, list.ScrollOffset.Y, 1f);

            list.ScrollTo(0, 0);
            ui.RunUntilIdle();
            messages[^1] = messages[^1] with { Text = "A detailed answer\n\n" + new string('a', 900) };
            transcript.Update(messages, false);
            ui.RunUntilIdle();
            Assert.AreEqual(0f, list.ScrollOffset.Y, 1f);
            ui.Click(ui.FindByText("Jump to latest"));
            ui.RunUntilIdle();
            Assert.AreEqual(list.MaxScrollOffset.Y, list.ScrollOffset.Y, 1f);
        }
    }
}
