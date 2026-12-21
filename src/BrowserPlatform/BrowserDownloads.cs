using Tryanks.Fuju.Web.Interop;

namespace Tcode;

public static class BrowserDownloads
{
    public static unsafe void Offer(string name, ReadOnlySpan<byte> content)
    {
        // SAFETY: Tryanks.Fuju.Web copies the name and bytes into a Blob download before the pins expire.
        fixed (char* filename = name)
        fixed (byte* data = content)
            Browser.fuju_domweb_file_download(filename, name.Length, data, content.Length);
    }
}
