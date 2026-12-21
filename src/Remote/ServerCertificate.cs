using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;

namespace Tcode.Remote;

internal static class ServerCertificate
{
    // Schannel needs a key container and macOS rejects EphemeralKeySet.
    // DefaultKeySet cleans up the temporary container on certificate disposal.
    internal static X509KeyStorageFlags Storage => OperatingSystem.IsMacOS() || OperatingSystem.IsWindows()
        ? X509KeyStorageFlags.DefaultKeySet : X509KeyStorageFlags.EphemeralKeySet;

    internal static X509Certificate2 FromPem(string certificate, string privateKey)
    {
        var leaf = X509Certificate2.CreateFromPemFile(certificate, privateKey);
        if (!OperatingSystem.IsWindows()) return leaf;
        using (leaf)
        {
            byte[] buffer = leaf.Export(X509ContentType.Pkcs12);
            try { return X509CertificateLoader.LoadPkcs12(buffer, null, Storage); }
            finally { CryptographicOperations.ZeroMemory(buffer); }
        }
    }
}
