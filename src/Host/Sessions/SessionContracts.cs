namespace Tcode.Host;

public partial interface ISessionDriver
{
    SessionTimeline Timeline(SessionState session);
}

public partial interface IProviderSession
{
    bool ConfigurationChanged { get; }
    void RequireInputAllowed();
}
