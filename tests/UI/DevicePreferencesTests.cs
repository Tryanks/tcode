using System.Text.Json.Nodes;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class DevicePreferencesTests
{
    [TestMethod]
    public void UpdatingANavigationBranchPreservesOtherClientsAndUnreadableFiles()
    {
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        var temp = Directory.CreateTempSubdirectory("tcode-device-");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", temp.FullName);
            var file = Path.Combine(temp.FullName, "mobile.json");
            File.WriteAllText(file, """{"last_host_id":"old","future":7,"window_size":[900,600],"navigation":{"panel":"diff"}}""");
            DevicePreferences.Save(123, "navigation", "read_receipts", "old", "full", "thread");
            var saved = JsonNode.Parse(File.ReadAllText(file))!;
            Assert.AreEqual(7, (int?)saved["future"]);
            Assert.AreEqual("diff", (string?)saved["navigation"]?["panel"]);
            Assert.AreEqual(123, (int?)saved["navigation"]?["read_receipts"]?["old"]?["full"]?["thread"]);
            Assert.AreEqual("old", DevicePreferences.LastHost);
            Assert.AreEqual(900, DevicePreferences.WindowSize.Width);

            File.WriteAllText(file, "invalid");
            DevicePreferences.Save("ja", "language");
            Assert.AreEqual("invalid", File.ReadAllText(file));
            Assert.IsNotNull(DevicePreferences.Error);
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            temp.Delete(recursive: true);
        }
    }
}
