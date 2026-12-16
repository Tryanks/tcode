using System.IO.Compression;
using Tcode.Remote;

namespace Tcode.Traverse.Tests;

public sealed partial class InstanceTests
{
    private string LegacyPath()
    {
        var path = Path.Combine(root.FullName, "pkarr.redb");
        using var input = new GZipStream(typeof(InstanceTests).Assembly.GetManifestResourceStream("pkarr.redb.gz")!,
            CompressionMode.Decompress);
        using var output = File.Create(path);
        input.CopyTo(output);
        return path;
    }

    [TestMethod]
    public void SignedRecordsFromTheReleasedRedbFormatAreImportedOnce()
    {
        var path = LegacyPath();
        var original = File.ReadAllBytes(path);
        string[] keys =
        [
            Pkarr.Id("7agx644iebn3q9k56s8xtmidwy4zj3dpocaq8twyhfbyhj1b3zay"),
            Pkarr.Id("nu8pwkfiqcc8ek69kkxhscndz38rmaypfsyagr85jq3jsrj3rmmy")
        ];
        using (var first = new PacketStore(root.FullName, 0))
        {
            foreach (var id in keys)
            {
                var packet = first.Get(id);
                Assert.IsNotNull(packet);
                var target = Pkarr.Read(id, packet);
                Assert.AreEqual("https://relay.example/", target.Target.Relay);
                Assert.AreEqual(1640995200000000L, target.Micros);
            }
            Assert.AreEqual(2, first.Evict(long.MaxValue));
        }
        using var reopened = new PacketStore(root.FullName, 0);
        foreach (var id in keys) Assert.IsNull(reopened.Get(id));
        CollectionAssert.AreEqual(original, File.ReadAllBytes(path));
    }

    [TestMethod]
    public void LegacyImportRejectsAnInvalidCommitAndRetriesAfterRecovery()
    {
        var path = LegacyPath();
        var data = File.ReadAllBytes(path);
        var damaged = data.ToArray();
        damaged[64 + (data[9] & 1) * 128 + 112] ^= 1;
        File.WriteAllBytes(path, damaged);
        Assert.Throws<InvalidDataException>(() => new PacketStore(root.FullName, 0));
        CollectionAssert.AreEqual(damaged, File.ReadAllBytes(path));
        File.WriteAllBytes(path, data);
        using var recovered = new PacketStore(root.FullName, 0);
        Assert.AreEqual(2, recovered.Evict(long.MaxValue));
    }
}
