using Fuju;

namespace Tcode;

[Main]
public sealed class MainApp : App
{
    protected override Window MainWindow() => Window("Tcode", new Size(1200, 800), () => new Machines());
}
