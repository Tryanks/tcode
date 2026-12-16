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
// Bump once when cutting a release with changed wire behaviour (principle 9).
internal static class ProtocolVersion
{
    internal const int Current = 38;
}
