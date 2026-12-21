using System.Text.Json.Nodes;

namespace Tcode.Remote;

// Unreleased
// - #1250 adds authenticated browser access and per-device revocation,
//   browser_access subscriptions and one-use browser_invitation grants for
//   read-only or space access, profile migration and richer review events.
// - #1255 adds ask_side_question, side_answer and the side_questions flag.
// - #1250 advertises endpoint.field_updates for atomic set_endpoint_field patches.
// - #1250 adds optional refresh_models.profile_id and providers.catalog_status.
// - #1250 accepts an optional last_seen_checkpoint for rewind previews and submissions.
// - #1250 reports optional listing_requested per attached MCP server.
internal static class ProtocolVersion
{
    internal const int Current = 41;
    internal const int Minimum = 40;

    // The two released exact-match protocols predate range negotiation.
    internal static int Previous(int offered) => offered switch { Current => 39, 39 => 38, _ => 0 };

    internal static JsonObject Header(string type, int offered = Current)
    {
        var line = new JsonObject { ["type"] = type, ["protocol_version"] = offered };
        if (offered == Current) line["version"] = Description();
        return line;
    }

    internal static JsonObject Description() => new()
    {
        ["protocol_version"] = Current, ["min_protocol_version"] = Minimum
    };

    internal static bool Accept(JsonObject line, out int response)
    {
        response = Current;
        if (line["protocol_version"] is not JsonValue number || !number.TryGetValue<int>(out var peer))
            return false;
        if (line["version"] is null)
        {
            if (peer is not (38 or 39 or Minimum or Current)) return false;
            response = peer;
            return true;
        }
        return line["version"] is JsonObject version
            && version["protocol_version"] is JsonValue declared
            && declared.TryGetValue<int>(out var actual) && actual == peer
            && version["min_protocol_version"] is JsonValue floor
            && floor.TryGetValue<int>(out var minimum) && minimum > 0
            && minimum <= peer && minimum <= Current && peer >= Minimum;
    }

    internal static bool AcceptedReply(JsonObject reply, int offered) =>
        (string?)reply["type"] == "hello_ok" && Accept(reply, out var response)
        && (offered == Current ? response >= Minimum : response == offered);

    internal static int LegacyMachineVersion(JsonObject reply, int offered)
    {
        if (offered != Current || reply["version"] != null || (string?)reply["type"] != "machine_reply"
            || reply["result"] is not JsonObject result || result["Ok"] != null || result["Err"] is not JsonObject error
            || (string?)error["code"] != "protocol_mismatch") return 0;
        foreach (int version in new[] { 39, 38 })
            if ((string?)error["message"] is string message &&
                (message == $"this machine speaks protocol {version}, the caller {offered}" ||
                 message == $"This machine speaks protocol {version}.")) return version;
        return 0;
    }

    internal static bool LegacyRejection(JsonObject reply) =>
        (string?)reply["type"] == "hello_rejected" && (string?)reply["reason"] == "protocol"
        && reply["version"] is null;
}
