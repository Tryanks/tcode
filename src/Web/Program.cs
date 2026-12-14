using Tryanks.Fuju.Web;
using Tryanks.Fuju.Web.Typography;

namespace Tcode;

internal static class Program
{
    private static async Task<int> Main()
    {
        using var fonts = new WebTextSystem();
        return await WebPlatform.RunAsync(new MainApp(), new BundledTextSystem(fonts));
    }
}
