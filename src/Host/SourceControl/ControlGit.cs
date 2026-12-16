using System.Text.Json.Nodes;

namespace Tcode.Host;

public partial interface IWorkspaceGit
{
    Task<JsonNode?> RunControlGitAsync(HostCall call);
}
