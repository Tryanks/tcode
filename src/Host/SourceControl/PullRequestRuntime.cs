using System.Text.Json.Nodes;

namespace Tcode.Host;

public partial interface IWorkspaceGit
{
    void AcknowledgeWake(SessionState session, string id, JsonObject key, string text);
}

public partial interface ISessionDriver
{
    void DiscardWakes(SessionState session, JsonObject? key);
}
