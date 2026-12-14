namespace Tcode.Host;

public partial interface ISessionDriver
{
    SessionTimeline Timeline(SessionState session);
    void RemoteReportTaken(SessionState child, string? reportId);
}

public partial interface IProviderSession
{
    bool ConfigurationChanged { get; }
    void RequireInputAllowed();
}
