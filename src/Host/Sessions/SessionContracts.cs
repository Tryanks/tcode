namespace Tcode.Host;

public partial interface ISessionDriver
{
    SessionTimeline Timeline(SessionState session);
    void Forget(SessionState session);
    void RemoteReportTaken(SessionState child, string? reportId);
    Task ReceiveRemoteReportAsync(SessionState lead, string machine, string thread, string report, string text, CancellationToken cancel);
}

public partial interface IProviderSession
{
    bool ConfigurationChanged { get; }
    void RequireInputAllowed();
}
