using System.Net;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
using Tcode.Remote;

namespace Tcode.Host.Web;

public sealed record BrowserOptions(IPEndPoint Listen, string Bundle, string? Certificate = null, string? Key = null,
    string? PublicName = null)
{
    public static BrowserOptions Local => new(new IPEndPoint(IPAddress.Loopback, 47420),
        Path.Combine(AppContext.BaseDirectory, "wwwroot"));
    public bool Loopback => IPAddress.IsLoopback(Listen.Address);

    private static X509KeyStorageFlags Storage => OperatingSystem.IsMacOS()
        ? X509KeyStorageFlags.DefaultKeySet : X509KeyStorageFlags.EphemeralKeySet;

    internal X509Certificate2 LoadCertificate(string root)
    {
        if (Certificate != null)
        {
            var external = Key == null
                ? X509CertificateLoader.LoadPkcs12FromFile(Certificate, null, Storage)
                : X509Certificate2.CreateFromPemFile(Certificate, Key);
            if (external.HasPrivateKey && external.NotAfter.ToUniversalTime() > DateTime.UtcNow &&
                external.NotBefore.ToUniversalTime() <= DateTime.UtcNow &&
                (PublicName == null || external.MatchesHostname(PublicName, allowCommonName: false))) return external;
            external.Dispose();
            throw new InvalidDataException("Use a valid TLS certificate and key matching the browser hostname.");
        }
        if (!Loopback || Key != null)
            throw new InvalidOperationException("A non-loopback browser listener requires --browser-cert and an existing password.");
        var path = Path.Combine(root, "managed", "localhost.pfx");
        if (File.Exists(path))
        {
            var existing = X509CertificateLoader.LoadPkcs12FromFile(path, null, Storage);
            if (existing.NotAfter.ToUniversalTime() > DateTime.UtcNow.AddDays(7) && existing.HasPrivateKey) return existing;
            existing.Dispose();
        }
        using var key = ECDsa.Create(ECCurve.NamedCurves.nistP256);
        var request = new CertificateRequest("CN=localhost", key, HashAlgorithmName.SHA256);
        var host = new SubjectAlternativeNameBuilder();
        host.AddDnsName("localhost");
        host.AddIpAddress(IPAddress.Loopback);
        host.AddIpAddress(IPAddress.IPv6Loopback);
        request.CertificateExtensions.Add(host.Build());
        request.CertificateExtensions.Add(new X509BasicConstraintsExtension(false, false, 0, true));
        request.CertificateExtensions.Add(new X509KeyUsageExtension(X509KeyUsageFlags.DigitalSignature, true));
        request.CertificateExtensions.Add(new X509EnhancedKeyUsageExtension(new OidCollection { new("1.3.6.1.5.5.7.3.1") }, true));
        var now = DateTimeOffset.UtcNow;
        using var created = request.CreateSelfSigned(now.AddMinutes(-5), now.AddDays(365));
        var pkcs12 = created.Export(X509ContentType.Pkcs12);
        ProfilePaths.CreatePrivateDirectory(Path.GetDirectoryName(path)!);
        var staging = path + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try
        {
            using (var file = new FileStream(staging, RemoteDirectory.PrivateOptions(FileMode.CreateNew)))
            {
                file.Write(pkcs12);
                file.Flush(flushToDisk: true);
            }
            File.Move(staging, path, true);
            return X509CertificateLoader.LoadPkcs12(pkcs12, null, Storage);
        }
        finally { File.Delete(staging); CryptographicOperations.ZeroMemory(pkcs12); }
    }
}
