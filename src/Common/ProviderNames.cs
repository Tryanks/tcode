namespace Tcode;

internal static class ProviderNames
{
    internal static bool NativeDuplicate(string? agentId) => agentId is "claude-acp" or "codex-acp" or "pi-acp"
        or "opencode" or "opencode-v2" or "cursor" or "grok-build" or "antigravity-acp";
}
