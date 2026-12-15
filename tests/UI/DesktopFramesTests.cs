using Fuju;
using Fuju.Testing;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class DesktopFramesTests
{
    private sealed class Counter : WindowExtension
    {
        internal int Frames;
        public override void OnFrameStart(TimeSpan timestamp) => Frames++;
    }

    [TestMethod]
    public void InactiveWindowsDelayFramesButFocusAndDisablingTheLimitRestoreFullSpeed()
    {
        using var backend = new TestPlatform();
        var platform = new DesktopFrames(backend);
        var host = WindowHost.Open(platform, new Window("Messages", new Size(480, 320), () => Text("Lyon")));
        try
        {
            var window = (TestWindow)host.Window;
            var count = new Counter();
            host.SetExtension(new WindowExtensionSlot<Counter>(), count);
            window.Settle();
            int first = count.Frames;
            Assert.IsGreaterThan(0, first);
            window.SetFocused(false);
            window.RequestFrame();
            window.Frame(TimeSpan.FromMilliseconds(10));
            Assert.AreEqual(first, count.Frames);
            Assert.IsNotNull(window.DelayedFrameAt);
            window.Wait(TimeSpan.FromMilliseconds(100));
            Assert.AreEqual(first + 1, count.Frames);

            window.RequestFrame();
            window.Frame(TimeSpan.FromMilliseconds(5));
            Assert.AreEqual(first + 1, count.Frames);
            window.SetFocused(true);
            window.Frame(TimeSpan.FromMilliseconds(5));
            Assert.AreEqual(first + 2, count.Frames);

            window.SetFocused(false);
            host.GetExtension(WindowFrames.Slot)!.Throttle = false;
            window.RequestFrame();
            window.Frame(TimeSpan.FromMilliseconds(5));
            Assert.AreEqual(first + 3, count.Frames);
        }
        finally { host.Close(); }
    }
}
