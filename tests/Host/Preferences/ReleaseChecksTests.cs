using System.Net;
using System.Net.Http.Headers;
using System.Text.Json.Nodes;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ReleaseChecksTests
{
    [TestMethod]
    [DataRow("v1.10.2", "v1.9.2", false, false)]
    [DataRow("1.9.10", "v1.10.0", false, true)]
    [DataRow("1.9.10", "v1.10.0", true, false)]
    [DataRow("1.9.10", "1.10.0-preview.1", false, false)]
    [DataRow("2.0.0-preview.1+sha", "2.0.0", false, true)]
    [DataRow("2.0.0", "2.0.0+revision", false, false)]
    [DataRow("v1.0.0", "v3.x.0", false, false)]
    public void ComparesPublishedVersions(string current, string next, bool preview, bool expected)
        => Assert.AreEqual(expected, ReleaseChecks.IsUpdate(current, next, preview));

    [TestMethod]
    public async Task KeepsLastValidReleaseThroughFailedChecksAndRevalidatesIt()
    {
        using var profile = new TemporaryProfile();
        await using var host = new HostRuntime(profile.Root);
        var feed = new Releases();
        host.Register(new ReleaseChecks(feed));
        await host.StartAsync();
        await host.OnHostAsync(() =>
        {
            var status = host.Extras["tcode_update"]!;
            host.CheckApplicationVersion();
            Assert.IsTrue((bool)status["update_available"]!);
            Assert.AreEqual("9999.0.0", (string?)status["latest"]);
            host.CheckApplicationVersion();
            Assert.IsNotNull(status["check_error"]);
            Assert.AreEqual(Releases.Url, (string?)status["release_url"]);
            host.CheckApplicationVersion();
            Assert.IsNull(status["check_error"]);
            Assert.IsFalse((bool)status["checking"]!);
            CollectionAssert.AreEqual(new string?[] { null, "\"current\"", "\"current\"" }, feed.Validators);
        });
    }

    private sealed class Releases : HttpMessageHandler
    {
        public const string Url = "https://github.com/Tryanks/tcode/releases/tag/v9999.0.0";
        public List<string?> Validators { get; } = [];

        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken token)
        {
            Validators.Add(request.Headers.IfNoneMatch.SingleOrDefault()?.Tag);
            if (Validators.Count == 3) return Task.FromResult(new HttpResponseMessage(HttpStatusCode.NotModified));
            var release = new JsonObject
            {
                ["tag_name"] = "v9999.0.0",
                ["html_url"] = Validators.Count == 1 ? Url : "https://github.com.example.org/Tryanks/tcode/releases/tag/v9999.0.0"
            };
            var response = new HttpResponseMessage(HttpStatusCode.OK) { Content = new StringContent(release.ToJsonString()) };
            response.Headers.ETag = new EntityTagHeaderValue(Validators.Count == 1 ? "\"current\"" : "\"invalid\"");
            return Task.FromResult(response);
        }
    }
}
