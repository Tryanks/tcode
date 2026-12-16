namespace Tcode.Host;

public partial interface IRemoteRuntime
{
    bool MovingProject(string? id);
    bool MovingThread(string id);
}
