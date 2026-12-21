using System.Net;
using System.Net.Sockets;
using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class PairLinksTests
{
    [TestMethod]
    public void ReplacingAnInvitationAndClosingThePickerBothStopDiscoveryWithoutSavingTheMachine()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-link-cancellation-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            File.WriteAllText(Path.Join(directory.FullName, "mobile.json"), """{"language":"en"}""");
            using var lookup = new TcpListener(IPAddress.Loopback, 0);
            lookup.Start();
            string Invite(char key, string name) =>
                $"tcode://pair?v=3&id={new string(key, 64)}&secret=AAAAAAAAAAAAAAAAAAAAAA&port=49222&traverse=" +
                Uri.EscapeDataString($"http://{lookup.LocalEndpoint}/{name}");
            var machines = new Machines(["Tcode", "--pair", Invite('a', "first"), "--address", "127.0.0.1"]);
            var limit = TimeSpan.FromSeconds(10);
            using var app = UITest.Mount(() => machines, new Size(1200, 800));
            void CancelDiscovery(string path, Action cancel)
            {
                using var request = app.Await(lookup.AcceptTcpClientAsync(), limit);
                using var reader = new StreamReader(request.GetStream());
                StringAssert.StartsWith(app.Await(reader.ReadLineAsync(), limit)!, $"GET /{path}/relays.json ");
                while (app.Await(reader.ReadLineAsync(), limit) is { Length: > 0 }) { }
                cancel();
                Assert.IsNull(app.Await(reader.ReadLineAsync(), limit));
                Assert.IsEmpty(app.Await(Connection.ListHostsAsync(), limit));
                Assert.AreEqual("", machines.Failure);
            }
            try
            {
                string next = Invite('b', "replacement");
                CancelDiscovery("first", () => PairLinks.Receive(next));
                app.RunUntil(() => machines.Invitation == next, limit);
                Assert.IsEmpty(app.FindAllContainingText("Machine's IP address"));
                app.Click(app.FindByLabel("Connect"));
                CancelDiscovery("replacement", () => app.Click(app.FindByLabel("Back")));
                Assert.AreEqual("", machines.Invitation);
            }
            finally { app.Await(machines.ConfirmQuit(), limit); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(true);
        }
    }

    [TestMethod]
    public void OpeningAnInvitationTargetsItsOwnWindowEvenWhenAnotherIsActive()
    {
        var first = new List<string>();
        var second = new List<string>();
        using var one = new CancellationTokenSource();
        using var two = new CancellationTokenSource();
        const string cold = "tcode://pair?v=3&cold";
        const string warm = "tcode://pair?v=3&warm";
        try
        {
            PairLinks.Receive(cold, "studio");
            PairLinks.Listen(second.Add, two.Token, "laptop");
            PairLinks.Listen(first.Add, one.Token, "studio");
            PairLinks.Receive(warm, "laptop");
            CollectionAssert.AreEqual(new[] { cold }, first);
            CollectionAssert.AreEqual(new[] { warm }, second);
        }
        finally { one.Cancel(); two.Cancel(); }
    }

    [TestMethod]
    public void AnInvitationCanArriveBeforeTheWindowAndIsDeliveredOnlyOnce()
    {
        var received = new List<string>();
        using var firstWindow = new CancellationTokenSource();
        using var secondWindow = new CancellationTokenSource();
        const string first = "tcode://pair?v=3&first";
        const string second = "tcode://pair?v=3&second";
        PairLinks.Receive(first);
        PairLinks.Listen(received.Add, firstWindow.Token);
        PairLinks.Receive("https://pair/?ignore");
        PairLinks.Receive("tcode://other/?ignore");
        PairLinks.Receive("tcode://pair?" + new string('x', 1024));
        firstWindow.Cancel();
        PairLinks.Receive(second);
        PairLinks.Listen(received.Add, secondWindow.Token);
        CollectionAssert.AreEqual(new[] { first, second }, received);
        secondWindow.Cancel();
    }
}
