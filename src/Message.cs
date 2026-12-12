namespace Tcode;

internal sealed record Message(Guid Id, string Role, string Text, AgentImage[]? Images = null);
