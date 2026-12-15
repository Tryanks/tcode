using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;

namespace Tcode.Host.Web;

internal sealed partial class BrowserAccounts
{
    private sealed record Invitation(byte[] Hash, long Expires, string? SpaceId)
    {
        internal bool Matches(string text) =>
            CryptographicOperations.FixedTimeEquals(Hash, SHA256.HashData(Encoding.UTF8.GetBytes(text)));
    }

    private Invitation? invitation;

    internal long? PendingUntil
    {
        get { lock (gate) return invitation is { } pending && pending.Expires > Now ? pending.Expires : null; }
    }

    internal string Invite(string? space)
    {
        var code = "tcode-web-" + Convert.ToHexStringLower(RandomNumberGenerator.GetBytes(32));
        lock (gate)
        {
            if (settings["password"] == null) throw new ProtocolException("invalid_state", "Set a browser password first.");
            invitation = new(SHA256.HashData(Encoding.UTF8.GetBytes(code)), Now + 600, space);
        }
        Changed?.Invoke();
        return code;
    }

    internal void CancelInvitation()
    {
        lock (gate) invitation = null;
        Changed?.Invoke();
    }

    internal void RefreshSpaces(Func<string, HostPeer?> resolve)
    {
        lock (gate)
        {
            if (invitation?.SpaceId is { } pending && resolve(pending) == null) invitation = null;
            foreach (var (id, peers) in active.ToArray())
                if (peers.Values.Any(peer => peer.SpaceId is { } space && !peer.HasSameScope(resolve(space))))
                    Disconnect(id);
            var next = (JsonObject)settings.DeepClone();
            var removed = Devices(next).Where(row => (string?)row["space_id"] is { } id && resolve(id) == null).ToList();
            if (removed.Count > 0)
            {
                foreach (var row in removed) row.Parent!.AsArray().Remove(row);
                Save(next);
            }
        }
        Changed?.Invoke();
    }
}
