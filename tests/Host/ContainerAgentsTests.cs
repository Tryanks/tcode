using Tcode.Host.Providers;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ContainerAgentsTests
{
    [TestMethod]
    public void ReconcileInstalledHarnessesWithoutReplacingUserProgramsOrLogins()
    {
        if (!OperatingSystem.IsLinux()) return;
        var data = Directory.CreateTempSubdirectory("tcode-agents-");
        try
        {
            var home = data.CreateSubdirectory("home").FullName;
            var prefix = data.CreateSubdirectory("agents/amd64/npm").FullName;
            var links = data.CreateSubdirectory("agents/bin").FullName;
            void Prepare(string? selection) => ContainerAgents.Prepare(selection, home, prefix, links);
            foreach (var item in ProviderCapabilities.Native.Select(Harness.Get))
            {
                string path = item.NpmPackage == null ? Path.Combine(home, ".local/bin") : Path.Combine(prefix, "bin");
                Directory.CreateDirectory(path);
                File.CreateSymbolicLink(Path.Combine(path, item.Program!), "/usr/bin/true");
            }
            File.CreateSymbolicLink(Path.Combine(home, ".local/bin/agent"), "/usr/bin/true");
            File.CreateSymbolicLink(Path.Combine(data.CreateSubdirectory("home/.grok/bin").FullName, "grok"), "/usr/bin/true");
            var login = Path.Combine(home, ".grok", "preferences.json");
            File.WriteAllText(login, "{}");
            var extra = Path.Combine(links, "another");
            File.WriteAllText(extra, "custom");
            string? Linked(string name) => new FileInfo(Path.Combine(links, name)).LinkTarget;

            Prepare(null);
            Assert.AreEqual(Path.Combine(home, ".local/bin/agent"), Linked("agent"));
            Assert.AreEqual(Path.Combine(home, ".local/bin/cursor-agent"), Linked("cursor-agent"));
            Assert.AreEqual(Path.Combine(home, ".grok/bin/grok"), Linked("grok"));
            Assert.AreEqual(Path.Combine(home, ".local/bin/agy"), Linked("agy"));
            Assert.Throws<ArgumentException>(() => Prepare("codex,unknown"));
            Assert.IsNotNull(Linked("agent"));

            Prepare("grok,grok, pi");
            Assert.IsNull(Linked("agent"));
            Assert.IsNull(Linked("cursor-agent"));
            Assert.IsNull(Linked("agy"));
            Assert.IsNotNull(Linked("grok"));
            Prepare("");
            Assert.IsNull(Linked("grok"));
            Assert.AreEqual("{}", File.ReadAllText(login));
            Assert.AreEqual("custom", File.ReadAllText(extra));
            Assert.IsTrue(File.Exists(Path.Combine(home, ".local/bin/agent")));
        }
        finally { data.Delete(recursive: true); }
    }
}
