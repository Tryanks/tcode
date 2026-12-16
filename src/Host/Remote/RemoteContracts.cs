namespace Tcode.Host;

public partial interface IRemoteRuntime
{
    void SettleRemoteChildren(SessionState lead);
}
