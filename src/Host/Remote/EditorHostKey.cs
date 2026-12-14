using System.Security.Cryptography;
using System.Text;
using Microsoft.DevTunnels.Ssh.Algorithms;
using Microsoft.DevTunnels.Ssh.IO;
using Tcode.Remote;
using static Tcode.Remote.IrohNative;
using Buffer = Microsoft.DevTunnels.Ssh.Buffer;

namespace Tcode.Host;

internal sealed class EditorHostKey : IKeyPair
{
    private const string Format = "OPENSSH PRIVATE KEY";
    private static ReadOnlySpan<byte> Magic => "openssh-key-v1\0"u8;
    internal const string Algorithm = "ssh-ed25519";
    private byte[]? seed;
    private byte[]? id;
    public string KeyAlgorithmName => Algorithm;
    public bool HasPrivateKey => seed != null;
    public string? Comment { get; set; }

    public EditorHostKey() { }
    internal EditorHostKey(byte[] key)
    {
        seed = key;
        id = Convert.FromHexString(IrohEndpoint.PublicId(key));
    }

    public void SetPublicKeyBytes(Buffer keyBytes)
    {
        var reader = new SshDataReader(keyBytes);
        if (reader.ReadString(Encoding.ASCII) != Algorithm) throw new InvalidDataException("Invalid host key type.");
        var bytes = reader.ReadBinary();
        if (bytes.Count != 32 || reader.Available != 0) throw new InvalidDataException("Invalid host key.");
        id = bytes.ToArray();
    }

    public Buffer GetPublicKeyBytes(string? algorithmName = null)
    {
        var writer = new SshDataWriter();
        writer.Write(Algorithm, Encoding.ASCII);
        writer.WriteBinary(Buffer.From(id ?? throw new InvalidOperationException("Missing public key.")));
        return writer.ToBuffer();
    }

    internal static async Task<EditorHostKey> LoadAsync(string directory, CancellationToken cancel)
    {
        var path = Path.Combine(directory, "ssh_host_ed25519_key");
        if (File.Exists(path))
        {
            var encoded = await File.ReadAllTextAsync(path, cancel);
            var pem = PemEncoding.Find(encoded);
            if (encoded[pem.Label] != Format) throw new InvalidDataException("Unsupported SSH key type.");
            var decoded = Convert.FromBase64String(encoded[pem.Base64Data]);
            try { return Decode(decoded); }
            finally { CryptographicOperations.ZeroMemory(decoded); }
        }
        var created = new EditorHostKey(RandomNumberGenerator.GetBytes(32));
        try { await PrivateFile.WriteAsync(path, created.Encode(), cancel); }
        catch { created.Dispose(); throw; }
        return created;
    }

    private static EditorHostKey Decode(byte[] decoded)
    {
        static InvalidDataException Invalid() => new("Invalid Tcode SSH host key.");
        if (!decoded.AsSpan().StartsWith(Magic)) throw Invalid();
        var reader = new SshDataReader(Buffer.From(decoded)) { Position = Magic.Length };
        if (reader.ReadString(Encoding.ASCII) != "none" || reader.ReadString(Encoding.ASCII) != "none" ||
            reader.ReadBinary().Count != 0 || reader.ReadUInt32() != 1) throw Invalid();
        var publicKey = reader.ReadBinary();
        var body = new SshDataReader(reader.ReadBinary());
        if (reader.Available != 0 || body.ReadUInt32() != body.ReadUInt32() || body.ReadString(Encoding.ASCII) != Algorithm)
            throw Invalid();
        var bytes = body.ReadBinary();
        var privateKey = body.ReadBinary();
        if (bytes.Count != 32 || privateKey.Count != 64 || !bytes.Span.SequenceEqual(privateKey.Span[32..])) throw Invalid();
        var key = new EditorHostKey(privateKey.Span[..32].ToArray()) { Comment = body.ReadString(Encoding.UTF8) };
        if (key.GetPublicKeyBytes().Span.SequenceEqual(publicKey.Span) && bytes.Span.SequenceEqual(key.id)) return key;
        key.Dispose();
        throw Invalid();
    }

    private string Encode()
    {
        var body = new SshDataWriter();
        uint check = BitConverter.ToUInt32(RandomNumberGenerator.GetBytes(4));
        body.Write(check);
        body.Write(check);
        body.Write(Algorithm, Encoding.ASCII);
        body.WriteBinary(Buffer.From(id!));
        body.WriteBinary(Buffer.From([.. seed!, .. id!]));
        body.Write(Comment ?? "Tcode", Encoding.UTF8);
        for (byte i = 1; body.Position % 8 != 0; i++) body.Write(i);
        var writer = new SshDataWriter();
        writer.Write(Buffer.From(Magic.ToArray()));
        writer.Write("none", Encoding.ASCII);
        writer.Write("none", Encoding.ASCII);
        writer.WriteBinary(Buffer.From([]));
        writer.Write(1u);
        writer.WriteBinary(GetPublicKeyBytes());
        writer.WriteBinary(body.ToBuffer());
        string encoded = PemEncoding.WriteString(Format, writer.ToBuffer().Span);
        body.ToBuffer().Clear();
        writer.ToBuffer().Clear();
        return encoded + "\n";
    }

    private sealed class Signature(EditorHostKey key) : ISigner, IVerifier
    {
        public int DigestLength => 64;
        public void Dispose() { }

        public void Sign(Buffer data, Buffer result)
        {
            if (key.seed == null || result.Count != DigestLength) throw new InvalidOperationException("SSH signing key unavailable.");
            Status status = default;
            var secret = SecretKeyFromBytes(NativeBuffer.Bytes(key.seed), ref status);
            status.Check();
            var signed = SecretKeySign(secret, NativeBuffer.Bytes(data.Span), ref status);
            status.Check();
            var bytes = SignatureToBytes(signed, ref status);
            status.Check();
            bytes.Payload().CopyTo(result.Span);
        }

        public bool Verify(Buffer data, Buffer signature)
        {
            if (key.id == null || signature.Count != DigestLength) return false;
            try
            {
                Status status = default;
                var publicKey = EndpointIdFromBytes(NativeBuffer.Bytes(key.id), ref status);
                status.Check();
                var signed = SignatureFromBytes(NativeBuffer.Bytes(signature.Span), ref status);
                status.Check();
                EndpointIdVerify(publicKey, NativeBuffer.Bytes(data.Span), signed, ref status);
                status.Check();
                return true;
            }
            catch (IOException) { return false; }
        }
    }

    internal sealed class Ed25519() : PublicKeyAlgorithm(Algorithm, Algorithm, "SHA512")
    {
        public override IKeyPair CreateKeyPair() => new EditorHostKey();
        public override IKeyPair GenerateKeyPair(int? keySizeInBits = null)
            => new EditorHostKey(RandomNumberGenerator.GetBytes(32));
        public override ISigner CreateSigner(IKeyPair keyPair) => new Signature((EditorHostKey)keyPair);
        public override IVerifier CreateVerifier(IKeyPair keyPair) => new Signature((EditorHostKey)keyPair);
    }

    public void Dispose()
    {
        if (seed != null) CryptographicOperations.ZeroMemory(seed);
        seed = null;
    }
}
