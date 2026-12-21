using Fuju;
using Fuju.Linux.Typography;
using Fuju.Testing;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class LinuxTypographyTests
{
    [TestMethod]
    [DataRow(ThemeMode.Light)]
    [DataRow(ThemeMode.Dark)]
    public void EveryMarkdownHeadingPaintsVisibleGlyphs(ThemeMode mode)
    {
        var light = AppTheme.Light;
        var dark = AppTheme.Dark;
        try
        {
            DesignWindow.SetFallbackColors();
            var levels = Enumerable.Range(1, 6);
            var source = string.Join("\n\n", levels.Select(i => $"{new string('#', i)} Heading {i}"));
            using var fonts = new LinuxTextSystem();
            using var ui = UITest.Mount(() => Column(Workspace.MessageMarkdown(source))
                .Font(Design.Sans).Foreground(Design.Ink).Background(DesignWindow.Canvas).Grow(),
                new Size(480, 420), new TestOptions { TextSystem = fonts });
            ui.SetThemeMode(mode);
            ui.AdvanceTime(TimeSpan.FromSeconds(1));
            var image = ui.Capture();
            foreach (int level in levels)
            {
                var bounds = ui.FindByText($"Heading {level}").BoundsInWindow;
                int pixels = 0;
                for (int y = (int)bounds.Y; y < bounds.Bottom; y++)
                    for (int x = (int)bounds.X; x < bounds.Right; x++)
                        if (Pixel.Distance(image[x, y], image[image.Width - 1, y]) > 48) pixels++;
                Assert.IsGreaterThan(20, pixels, $"Heading {level} was laid out but not visible in {mode} mode.");
            }
        }
        finally
        {
            AppTheme.Light = light;
            AppTheme.Dark = dark;
        }
    }
}
