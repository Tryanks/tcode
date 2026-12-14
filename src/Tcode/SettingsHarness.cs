using System.Globalization;
using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private static uint BuiltinHarnessColor(string kind) => kind switch
    {
        "codex" => 0x8B5CF6, "claude" or "claude_code" => 0xD97757, "pi" => 0x4D9ABF,
        "opencode" or "open_code" => 0x22A06B, "cursor" => 0x9CA3AF, "grok" => 0x71717A,
        "antigravity" => 0x4285F4, _ => 0
    };

    private uint AccountColor(string kind, string id, JsonNode? profile, bool builtin)
    {
        var accent = ((string?)profile?["accent_color"])?.Trim().TrimStart('#');
        if (accent?.Length == 6 && uint.TryParse(accent, NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out uint rgb)) return rgb;
        if (builtin) return BuiltinHarnessColor(kind);
        // Match tcode_core::provider_colors, including collisions between saved profiles.
        uint[] palette = [0xF59E0B, 0x84CC16, 0x14B8A6, 0x06B6D4, 0x3B82F6, 0x4F46E5, 0xD946EF, 0xEC4899, 0xF43F5E, 0x6B7FD7];
        int Slot(string key)
        {
            ulong hash = 0xcbf29ce484222325;
            foreach (byte value in Encoding.UTF8.GetBytes(key)) hash = unchecked((hash ^ value) * 0x100000001b3);
            return (int)(hash % (uint)palette.Length);
        }
        var ids = Fields(Settings?["profiles"]).Select(entry => entry.Key)
            .Concat(Fields(Settings?["acp_agents"]).Select(entry => "acp:" + entry.Key));
        var used = new HashSet<int>();
        foreach (var key in ids.Order(StringComparer.Ordinal))
        {
            int slot = Slot(key);
            if (used.Count < palette.Length)
                while (!used.Add(slot)) slot = (slot + 1) % palette.Length;
            if (key == id) return palette[slot];
        }
        return palette[Slot(id)];
    }

    private static string MaskAccountEmail(string email)
    {
        static string Mask(int length) => new('•', Math.Max(1, length));
        var parts = email.Split('@', 2);
        if (parts.Length == 1) return Mask(email.EnumerateRunes().Count());
        var local = parts[0].EnumerateRunes().ToArray();
        string domain = parts[1];
        int dot = domain.LastIndexOf('.');
        string domainMask = dot < 0 ? Mask(domain.EnumerateRunes().Count()) : Mask(domain[..dot].EnumerateRunes().Count()) + domain[dot..];
        return (local.Length == 0 ? "" : local[0].ToString()) + Mask(local.Length - 1) + "@" + domainMask;
    }

    private static string? EndpointSummary(JsonNode? description, JsonNode? profile)
    {
        if (description == null) return null;
        var entries = Entries(profile?["env"]).ToList();
        string? baseVariable = (string?)description["base_url_env"], keyVariable = (string?)description["key_env"];
        if (!entries.Any(e => (string?)e["name"] is { Length: > 0 } name && (name == baseVariable || name == keyVariable))) return null;
        string? Value(string? name) => name == null ? null : (string?)entries.LastOrDefault(e =>
            (string?)e["name"] == name && (bool?)e["sensitive"] != true)?["value"];
        string? host = Value(baseVariable)?.Split("://", 2)[^1].Split('/')[0];
        return string.Join(" · ", new[] { host, Value((string?)description["model_env"]) }.Where(s => !string.IsNullOrEmpty(s)));
    }

    private string AccountSummary(JsonNode? snapshot)
    {
        if (snapshot?["status"] == null || (bool?)snapshot["checking"] == true) return L("providers.status.checking");
        var auth = snapshot["auth"];
        return ((string?)auth?["status"])?.ToLowerInvariant() switch
        {
            "unauthenticated" => L("providers.harness.signed_out"),
            "authenticated" => string.Join(" · ", new[] { (string?)auth?["label"],
                (string?)auth?["email"] is { Length: > 0 } email ? MaskAccountEmail(email) : null }.Where(s => !string.IsNullOrEmpty(s))),
            _ => ""
        };
    }

    private sealed class NativeServers(Workspace owner, string id, string name) : Component
    {
        private readonly Signal<JsonNode?> result = new(null);
        private readonly Signal<string?> error = new(null);
        protected override Node Build()
        {
            _ = Read();
            return Dynamic(() =>
            {
                if (error.Value == null && result.Value == null) return Spacer().Height(0);
                var rows = new List<Node>();
                foreach (var server in Entries(result.Value))
                {
                    string target = (string?)server["target"] ?? "";
                    if ((bool?)server["enabled"] == false)
                        target = owner.L("providers.harness.native_mcp_off").Replace("%{target}", target);
                    rows.Add(Column(SettingsBodyText(Field(server, "name")), SettingsDetailText(target))
                        .AlignItems(Align.Stretch).Gap(2).Padding(12, 10));
                }
                if (error.Value is {} reason)
                    rows.Add(Column(SettingsBodyText(owner.L("providers.harness.native_mcp_failed")),
                        SettingsDetailText(reason)).AlignItems(Align.Stretch).Gap(2).Padding(12, 10));
                else if (rows.Count == 0)
                    rows.Add(SettingsBodyText(owner.L("providers.harness.native_mcp_empty")).Padding(12, 10));
                return Column(owner.HarnessGroup(owner.L("providers.harness.native_mcp"), rows),
                    SettingsDetailText(owner.L("providers.harness.native_mcp_help").Replace("%{name}", name)).Padding(12, 8, 0, 0)).AlignItems(Align.Stretch);
            });
        }
        private async Task Read()
        {
            var response = await owner.Query("native_mcp_servers", new() { ["profile_id"] = id }).ConfigureAwait(false);
            if (Unmounted.IsCancellationRequested) return;
            owner.window.Post(() =>
            {
                if (Unmounted.IsCancellationRequested) return;
                if (response == null) error.Value = owner.Error ?? "";
                else result.Value = response["content"] ?? new JsonArray();
            });
        }
    }
}
