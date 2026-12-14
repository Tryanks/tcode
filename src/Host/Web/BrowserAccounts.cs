using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using Tcode.Remote;

namespace Tcode.Host.Web;

internal sealed class BrowserAccounts
{
    private const string FileName = "remote.json";
    private readonly RemoteDirectory data;
    private readonly SemaphoreSlim credentials = new(1);
    private readonly Lock gate = new();
    private JsonObject settings;
    private int attempts;
    private long retryAfter;
    private readonly Dictionary<string, HashSet<CancellationTokenSource>> active = new(StringComparer.Ordinal);
    internal event Action? Changed;
    internal string HostId { get; }
    internal string Name { get; }
    internal bool Configured { get { lock (gate) return settings["password"] != null; } }

    internal BrowserAccounts(string root, string name)
    {
        data = new RemoteDirectory(root);
        Name = name;
        settings = data.Read(FileName)?.AsObject() ?? new JsonObject
        {
            ["host_id"] = Guid.NewGuid().ToString(), ["host_name"] = name, ["devices"] = new JsonArray()
        };
        HostId = settings.Required("host_id");
        if (settings["devices"] == null) settings["devices"] = new JsonArray();
        if (settings["devices"] is not JsonArray) throw new InvalidDataException("Invalid browser device directory.");
    }

    internal static void Validate(string password)
    {
        if (password.EnumerateRunes().Count() < 8 || Encoding.UTF8.GetByteCount(password) > 1024)
            throw new ProtocolException("invalid_password", "A password must have at least 8 characters and at most 1024 bytes.");
    }

    private static JsonObject Password(string password)
    {
        const int iterations = 600000;
        byte[] salt = RandomNumberGenerator.GetBytes(16);
        var hash = Rfc2898DeriveBytes.Pbkdf2(password, salt, iterations, HashAlgorithmName.SHA256, 32);
        static JsonArray Array(byte[] bytes) => new(bytes.Select(value => (JsonNode?)JsonValue.Create((int)value)).ToArray());
        return new() { ["salt"] = Array(salt), ["hash"] = Array(hash), ["iterations"] = iterations };
    }

    private static bool Verify(string password, JsonObject expected)
    {
        static byte[] Bytes(JsonNode? data, int length)
        {
            if (data is not JsonArray list || list.Count != length) throw new InvalidDataException("Bad browser password record.");
            return list.Select(v => checked((byte)(int)v!)).ToArray();
        }
        var iterations = (int)expected["iterations"]!;
        if (iterations is < 1 or > 10000000) throw new InvalidDataException("Invalid password iteration count.");
        var actual = Rfc2898DeriveBytes.Pbkdf2(password, Bytes(expected["salt"], 16), iterations, HashAlgorithmName.SHA256, 32);
        return CryptographicOperations.FixedTimeEquals(actual, Bytes(expected["hash"], 32));
    }

    private void Save(JsonObject next)
    {
        next["host_name"] = Name;
        data.Save(FileName, next);
        settings = next;
    }

    internal async Task SetPasswordAsync(string password, bool revoke, CancellationToken cancel)
    {
        Validate(password);
        await credentials.WaitAsync(cancel).ConfigureAwait(false);
        try
        {
            var descriptor = await Task.Run(() => Password(password), cancel).ConfigureAwait(false);
            lock (gate)
            {
                var next = (JsonObject)settings.DeepClone();
                next["password"] = descriptor;
                if (revoke) next["devices"] = new JsonArray();
                Save(next);
                attempts = 0;
                retryAfter = 0;
                if (revoke) foreach (var id in active.Keys.ToArray()) Disconnect(id);
            }
        }
        finally { credentials.Release(); }
        Changed?.Invoke();
    }

    internal sealed record Device(string Id, string Name, long Expiry, bool ViewOnly);
    internal sealed record Grant(Device Device, string Secret);
    private static long Now => DateTimeOffset.UtcNow.ToUnixTimeSeconds();
    private static string Digest(string token) => Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(token)));
    private static JsonArray Devices(JsonObject store) => store["devices"]!.AsArray();
    private static long Expires(JsonObject row) => (long?)row["expires_unix"] ?? long.MaxValue;

    internal async Task<Grant?> LoginAsync(bool setup, string password, string name, string? platform,
        string? previous, CancellationToken cancel)
    {
        if (Encoding.UTF8.GetByteCount(password) > 1024) return null;
        if (setup) Validate(password);
        await credentials.WaitAsync(cancel).ConfigureAwait(false);
        try
        {
            JsonObject? expected;
            lock (gate)
            {
                if (Environment.TickCount64 < retryAfter) return null;
                expected = settings["password"] as JsonObject;
            }
            if (setup && expected != null) throw new ProtocolException("already_configured", "A password is already configured.");
            if (!setup && expected == null) return null;
            JsonObject? descriptor = setup ? await Task.Run(() => Password(password), cancel).ConfigureAwait(false) : null;
            if (!setup && !await Task.Run(() => Verify(password, expected!), cancel).ConfigureAwait(false))
            {
                lock (gate)
                {
                    if (++attempts >= 5)
                    {
                        retryAfter = Environment.TickCount64 + 60000;
                        attempts = 0;
                    }
                }
                return null;
            }
            cancel.ThrowIfCancellationRequested();
            var secret = Convert.ToBase64String(RandomNumberGenerator.GetBytes(32)).TrimEnd('=').Replace('+', '-').Replace('/', '_');
            var device = new Device(Guid.NewGuid().ToString(), name, Now + 30 * 86400, false);
            lock (gate)
            {
                var prior = Authenticate(previous);
                var next = (JsonObject)settings.DeepClone();
                if (descriptor != null) next["password"] = descriptor;
                var devices = Devices(next);
                for (int i = devices.Count - 1; i >= 0; --i)
                    if (devices[i] is JsonObject row && (Expires(row) <= Now || prior != null && row.Required("id") == prior.Id))
                        devices.RemoveAt(i);
                if (devices.Count >= 256) throw new ProtocolException("limit", "Remove unused browsers before adding another device.");
                devices.Add(new JsonObject
                {
                    ["id"] = device.Id, ["name"] = name, ["created_unix"] = Now, ["expires_unix"] = device.Expiry,
                    ["token_sha256_hex"] = Digest(secret), ["platform"] = platform
                });
                Save(next);
                attempts = 0;
                retryAfter = 0;
                if (prior != null) Disconnect(prior.Id);
            }
            Changed?.Invoke();
            return new(device, secret);
        }
        finally { credentials.Release(); }
    }

    internal Device? Authenticate(string? token)
    {
        if (token is null || token.Length is < 32 or > 128) return null;
        var digest = Digest(token);
        lock (gate)
        {
            if (settings["password"] == null) return null;
            foreach (var row in Devices(settings).OfType<JsonObject>())
            {
                if ((string?)row["token_sha256_hex"] != digest || Expires(row) <= Now) continue;
                return new(row.Required("id"), row.Required("name"), Expires(row), (bool?)row["view_only"] == true);
            }
            return null;
        }
    }

    internal JsonArray List()
    {
        lock (gate)
        {
            var result = new JsonArray();
            foreach (var row in Devices(settings).OfType<JsonObject>())
            {
                if (Expires(row) <= Now) continue;
                var id = row.Required("id");
                result.Add(new JsonObject
                {
                    ["id"] = id, ["name"] = row.Required("name"), ["platform"] = row["platform"]?.DeepClone(),
                    ["created_unix"] = row["created_unix"]?.DeepClone(), ["view_only"] = (bool?)row["view_only"] == true,
                    ["online"] = active.ContainsKey(id)
                });
            }
            return result;
        }
    }

    internal bool Revoke(string id)
    {
        lock (gate)
        {
            var next = (JsonObject)settings.DeepClone();
            var devices = Devices(next);
            if (devices.OfType<JsonObject>().FirstOrDefault(device => (string?)device["id"] == id) is not { } entry)
                return false;
            devices.Remove(entry);
            Save(next);
            Disconnect(id);
        }
        Changed?.Invoke();
        return true;
    }

    private void Disconnect(string id)
    {
        if (active.Remove(id, out var connected))
            foreach (var source in connected) _ = source.CancelAsync();
    }

    internal bool Attach(Device device, CancellationTokenSource exit)
    {
        lock (gate)
        {
            if (device.Expiry <= Now || !Devices(settings).OfType<JsonObject>().Any(row => (string?)row["id"] == device.Id))
                return false;
            if (!active.TryGetValue(device.Id, out var peers)) active.Add(device.Id, peers = []);
            peers.Add(exit);
            if (device.Expiry < long.MaxValue) exit.CancelAfter(TimeSpan.FromSeconds(Math.Max(1, device.Expiry - Now)));
        }
        Changed?.Invoke();
        return true;
    }

    internal void Detach(Device device, CancellationTokenSource exit)
    {
        lock (gate)
            if (active.TryGetValue(device.Id, out var peers) && peers.Remove(exit) && peers.Count == 0) active.Remove(device.Id);
        Changed?.Invoke();
    }
}
